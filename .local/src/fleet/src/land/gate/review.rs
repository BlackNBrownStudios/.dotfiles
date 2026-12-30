//! The second agent's review: what makes a PR wait on one, the validate item that carries it, and its verdict
//! (`--verdict pass|fail --note <text>`), which that item's session posts as the review status.

use std::process::{Command, Stdio};

use super::ctx::{cut, git, has_word, piped, run, text, word, Ctx};
use super::{die, fail, Gate, Stop};
use crate::ancestry::adds_only_merges;
use crate::dispatch::validate::validate_slug;
use crate::json::{self, Value};
use crate::land::plumb::lastline;
use crate::land::verdict::body_mark;
use crate::queue::store::ACTIVE;

const WORKFLOW: &str = "it changes .github/workflows; check it for a leaked secret, a widened permissions grant or a pull_request_target checkout of the PR head";

/// GitHub's limit on a status description, in characters.
const DESC_MAX: usize = 140; // limit(fact): GitHub's commit status API

/// A state a validate item is still live in.
pub fn live(it: &Value) -> bool {
    ACTIVE.contains(&text(it, "state").as_str())
}

/// Why a GitHub PR that changes .github/workflows waits on a second agent, who checks it for a leaked secret or a
/// widened grant; None when it changes none. Forgejo runs no .github/workflows. Why: the human, 2026-12-07: CI plumbing
/// is not core work, so no workflow PR waits on them (the human merge of ar-6896 and ar-7206 is gone); a hold on every
/// workflow PR had parked three green PRs in a day (ar-7206).
// gate: al-workflow-gate
fn workflow_why(c: &Ctx, files: &str) -> Option<&'static str> {
    let on = c.fj.is_empty() && files.lines().any(|f| f.starts_with(".github/workflows/"));
    on.then_some(WORKFLOW)
}

/// Says a workflow change waits on a second agent, before the checks; validate reads the reason. Files that cannot be
/// read refuse.
pub fn workflow(c: &Ctx) -> Gate {
    if !c.fj.is_empty() {
        return Ok(());
    }
    let files = c.files().or_else(|why| {
        // gate: al-workflow-gate
        fail(
            "workflow",
            format!("could not read #{}'s changed files ({why}); re-run", c.pr),
        )
    })?;
    if workflow_why(c, &files).is_some() {
        println!("workflow: it changes .github/workflows, so a second agent reviews it");
    }
    Ok(())
}

/// The PR body carries a real `Review:` line (`body::review`); the factory definition's `when` says which tiers it holds.
// gate: al-review-gate
pub fn gate(c: &Ctx) -> Gate {
    if let Err(why) = crate::land::body::review(&c.body) {
        return fail("review", format!("tier-3 item {}: {why}", c.item));
    }
    println!("review: present (tier 3)");
    Ok(())
}

/// Why a PR that is not critical still waits on a second agent, None when it does not: a routine workflow change,
/// gate-guard's human-only label on it (LABEL in gate-guard, its one home), or a tier-3 item whose slug's salted cksum
/// is a multiple of REVIEW_SHARE. Unreadable labels: Err and why.
pub fn why(c: &Ctx, files: &str) -> Result<Option<String>, String> {
    if let Some(w) = workflow_why(c, files) {
        return Ok(Some(w.into()));
    }
    let labels = c
        .op(
            "pr-view",
            &[],
            &["labels", r#"[.labels[].name] | join(" ")"#],
        )
        .map_err(|e| format!("could not read #{}'s labels ({e})", c.pr))?;
    if !labels.is_empty() {
        let mut cmd = Command::new(format!("{}/gate-guard", c.land_bin));
        let (rc, out, err) = run(cmd.arg("label").stdin(Stdio::null()));
        if rc != 0 || out.is_empty() {
            let said = if err.is_empty() { &out } else { &err };
            return Err(format!("gate-guard label: {}", lastline(said)));
        }
        if has_word(&labels.to_lowercase(), &out.to_lowercase()) {
            return Ok(Some(format!(
                "the human applied {out}, so it loosens a gate"
            )));
        }
    }
    if c.tier != "3" {
        return Ok(None);
    }
    let share: std::num::NonZeroU32 = c.review_share.parse().map_err(|_| {
        format!(
            "REVIEW_SHARE {:?} is no whole number above 0",
            c.review_share
        )
    })?;
    let sampled = sample(&c.item)? % share == 0;
    Ok(sampled.then(|| format!("tier 3, one item in {share} sampled for a fresh review")))
}

/// The item's draw, `cksum <<<"review:<item>"`: salted, apart from dispatch's own samples of the slug (the trainee
/// gate's tier-3 share, route's model pick).
fn sample(item: &str) -> Result<u32, String> {
    let (_, out, err) = piped(&mut Command::new("cksum"), &format!("review:{item}\n"));
    word(&out, 0)
        .parse()
        .map_err(|_| format!("cksum printed {out:?} {err}, no number"))
}

/// The newest review status on SHA as (state, description), None when there is none. Forgejo's own list, not the
/// pr-head-checks op, which reads a warning as a pass.
pub fn status(c: &Ctx, sha: &str) -> Result<Option<(String, String)>, String> {
    let raw = c.op("pr-statuses", &[], &[sha])?;
    let all = json::parse(raw.trim()).ok_or("the statuses are not JSON")?;
    Ok(newest(&all, &c.review))
}

/// The newest of ALL's statuses by id; the first of those without one, as the forge lists the newest first.
fn newest(all: &Value, context: &str) -> Option<(String, String)> {
    let id = |s: &Value| s.at("id").text().parse::<u64>().unwrap_or(0);
    let ours = all.items().iter().filter(|s| text(s, "context") == context);
    let s = ours.reduce(|a, b| if id(b) > id(a) { b } else { a })?;
    let state = [text(s, "state"), text(s, "status")];
    let state = state.into_iter().find(|v| !v.is_empty())?;
    Some((state, text(s, "description")))
}

/// The first id among SESSIONS that also worked the author item.
pub fn worked_item<'a>(c: &Ctx, sessions: &'a str) -> Option<&'a str> {
    let theirs = c.of("sessions");
    sessions.split_whitespace().find(|s| has_word(&theirs, s))
}

/// The validate item that reviews THIS PR, "" for none. The item's one validate: field names the latest filed, and a
/// split item (public plus private, two PRs) files one per PR, so the field can name the other PR's. That one is no
/// duplicate of ours: leave it live. When the named item reviews another PR, look for ours by review_pr among the
/// item's validate items, any state (a pass or fail of ours is done by then), the newest filed. A named item with no
/// review_pr (filed before it was recorded) or one that cannot be read stays as named. A list that cannot be read is
/// None, no "none filed": the caller would file a second item beside a live one.
pub fn own_validate(c: &Ctx) -> Option<String> {
    let named = c.of("validate");
    if named.is_empty() {
        return Some(named);
    }
    let ours = c.pr_ref.to_lowercase();
    let Some(vit) = c.show(&named) else {
        return Some(named);
    };
    let reviews = text(&vit, "review_pr").to_lowercase();
    if reviews.is_empty() || reviews == ours {
        return Some(named);
    }
    let r = c.aq(&["list", "--json", "--state", "all"]);
    if r.rc != 0 {
        return None;
    }
    let all = json::slurp(&r.out, "agent-queue list").ok()?;
    Some(filed_for(&all, &validate_slug(&c.item, ""), &ours))
}

/// The newest filed of ALL whose name starts with PREFIX and that reviews OURS; a bare PR number (pr_ref has no repo)
/// matches by number.
fn filed_for(all: &[Value], prefix: &str, ours: &str) -> String {
    let bare = !ours.is_empty() && ours.bytes().all(|b| b.is_ascii_digit());
    let matches = |it: &&Value| {
        let pr = text(it, "review_pr").to_lowercase();
        text(it, "slug").starts_with(prefix)
            && (pr == ours || bare && pr.ends_with(&format!("#{ours}")))
    };
    all.iter()
        .filter(matches)
        .max_by_key(|it| text(it, "queued"))
        .map_or_else(String::new, |it| text(it, "slug"))
}

/// The head that would merge is SHA, or adds to it nothing but merges of the base that leave SHA's diff as it was
/// (`ancestry::adds_only_merges`: git's own, or a hand resolution that changes no file the review read). Any other
/// merge is not covered: a pass or a fail on SHA does not carry to it, and a new validate item reviews it (ar-11515).
pub fn covers(c: &Ctx, head: &str, sha: &str) -> bool {
    !sha.is_empty() && (head.starts_with(sha) || adds_only_merges(".", "HEAD", sha, || c.onto()))
}

/// The PR's body as the forge has it now, or why it could not be read.
pub fn body_now(c: &Ctx) -> Result<String, String> {
    c.op("pr-view", &[], &["body", ".body"])
}

/// The part of a validate item's name that says which head it reviews.
pub fn head_of(vslug: &str) -> &str {
    vslug.rsplit('-').next().unwrap_or("")
}

/// The item's record again, after this run changed it.
pub fn reread(c: &mut Ctx) -> bool {
    match c.show(&c.item) {
        Some(it) => {
            c.it = it;
            true
        }
        None => false,
    }
}

/// The item's validate: names another head's validate item, and this session is the live validate item filed for this
/// item (its slug is validate_slug's, it is tagged validate and `after:` this item): a requeued item whose new head's
/// validate item was filed while validate: kept the old name (ar-8356, ar-8632). validate: is pointed at it, so the
/// verdict posts, when it reviews the head now in the PR and its session did not work the item; any other session
/// leaves validate: as it is.
fn repoint(c: &mut Ctx, head: &str) -> Gate {
    let vs = crate::var("AGENT_QUEUE_ITEM");
    // Only the item for the head now in the PR: an older head's live item must not take the pointer from the newer one.
    if vs.is_empty() || vs != validate_slug(&c.item, head_of(&vs)) || !covers(c, head, head_of(&vs))
    {
        return Ok(());
    }
    // A session that worked the item is refused by the verdict, which must not have moved the pointer first.
    let sid = crate::var("CLAUDE_CODE_SESSION_ID");
    if sid.is_empty() || worked_item(c, &sid).is_some() {
        return Ok(());
    }
    let item = c.item.clone();
    let Some(vit) = c.show(&vs) else {
        eprintln!("validate: could not read {vs}, so {item}'s validate: is not checked against it");
        return Ok(());
    };
    let named = |key: &str, w: &str| has_word(&text(&vit, key), w);
    if !named("tags", "validate") || !named("after", &item) || !live(&vit) {
        return Ok(());
    }
    let old = Some(c.of("validate")).filter(|v| !v.is_empty());
    println!(
        "validate: {item}'s validate: named {}, now {vs}, the validate item filed for this head",
        old.as_deref().unwrap_or("no item")
    );
    if c.aq(&["set", &item, &format!("validate={vs}")]).rc != 0 {
        // gate: none
        return die(format!(
            "could not point {item}'s validate: at {vs}, the item this verdict comes from"
        ));
    }
    if reread(c) {
        Ok(())
    } else {
        // gate: none
        die(format!("could not re-read {item}"))
    }
}

/// The validate item this session is, or the refusal: a verdict comes from the item's validate item, in a session that
/// did not work the author item.
fn reviewer(c: &mut Ctx, head: &str) -> Gate<String> {
    let me = crate::var("AGENT_QUEUE_ITEM");
    let mine = |c: &Ctx| {
        own_validate(c).map_or_else(
            || {
                let who = if me.is_empty() { "this session" } else { me.as_str() };
                // gate: none
                die(format!("could not read {}'s validate items, so whether {who} is #{}'s is unknown; re-run", c.item, c.pr))
            },
            Ok,
        )
    };
    let mut vslug = mine(c)?;
    // Not this PR's own item by review_pr: the field may still name an older head's item of this PR.
    if me != vslug {
        repoint(c, head)?;
        vslug = mine(c)?;
    }
    let item = &c.item;
    if vslug.is_empty() || me != vslug {
        let want = if vslug.is_empty() {
            "none filed"
        } else {
            vslug.as_str()
        };
        let who = if me.is_empty() {
            "a session with no queue item"
        } else {
            me.as_str()
        };
        // gate: al-verdict-gate
        return die(format!(
            "--verdict comes from the session of {item}'s validate item ({want}), not {who}"
        ));
    }
    // A verdict names its session, so validate can tell it from the author's; with none it could be anyone's.
    let sid = crate::var("CLAUDE_CODE_SESSION_ID");
    if sid.is_empty() {
        // gate: al-verdict-gate
        return die(format!("--verdict needs CLAUDE_CODE_SESSION_ID: the verdict must come from a session other than {item}'s"));
    }
    if worked_item(c, &sid).is_some() {
        // gate: al-verdict-gate
        return die(format!(
            "session {sid} also worked {item}: the verdict must come from another agent"
        ));
    }
    Ok(vslug)
}

/// The commit the verdict's status goes on: HEAD, or the reviewed head when HEAD only merged the base into it (this
/// session's own catch-up push, before a timed-out re-run), which validate's covers carries to HEAD (ucp-4257).
fn verdict_sha(c: &Ctx, vslug: &str, head: &str) -> Gate<String> {
    let vhead = head_of(vslug);
    if head.starts_with(vhead) {
        return Ok(head.into());
    }
    let Ok(sha) = git(&[
        "rev-parse",
        "--verify",
        "-q",
        &format!("{vhead}^{{commit}}"),
    ]) else {
        // gate: none
        return die(format!("{vslug} names {vhead}, a commit this checkout cannot read: fetch the PR, or review the head it names"));
    };
    // covers counts commits outside the base's ref, so a stale ref would read main's own as the PR's
    if let Err(e) = c.fetch(".", &[&c.remote, &c.base]) {
        // gate: none
        return die(format!("could not fetch {} ({e}), so whether HEAD only merged it into {vhead} is unknown; re-run", c.onto()));
    }
    let (at, base) = (cut(head), &c.base);
    if !covers(c, head, vhead) {
        // gate: al-verdict-gate
        return die(format!("{vslug} reviews {vhead}, but HEAD is {at}, which is more than a merge of {base} into it: review the head it names"));
    }
    println!("validate: HEAD {at} only merged {base} into {vhead}, so the verdict goes on {vhead}");
    Ok(sha)
}

/// `--verdict pass|fail --note <text>`, run by the validate item's session from its worktree at the head it reviewed.
/// It posts the review status on that head ("<vslug>: <note>") and keeps the whole note on the validate item. A fail
/// also takes the PR out of its base's merge queue and clears its auto-merge (`pr-dequeue --failed-by`, whose doc says
/// why), then sends the author item back to the queue with the findings and stops, the PR left open; a pass goes on to
/// land, where validate reads the status back. skip-guard denies posting that status any other way. POLL is QUEUE_POLL.
pub fn verdict(c: &mut Ctx, poll: u64) -> Gate {
    if c.verdict.is_empty() {
        return Ok(());
    }
    let Ok(head) = git(&["rev-parse", "HEAD"]) else {
        // gate: none
        return die("could not read this checkout's HEAD");
    };
    let vslug = reviewer(c, &head)?;
    let sha = verdict_sha(c, &vslug, &head)?;
    let (at, review, verdict) = (cut(&sha), &c.review, &c.verdict);
    let state = if verdict == "pass" {
        "success"
    } else {
        "failure"
    };
    // The description keeps its "<vslug>: " prefix, which validate matches.
    if vslug.chars().count() + 3 > DESC_MAX {
        // gate: none
        return die(format!(
            "{vslug} is too long for the {review} status's {DESC_MAX}-character description"
        ));
    }
    let mark = if c.body_only {
        let body = body_now(c).or_else(|e| {
            // gate: none
            die(format!(
                "could not read #{}'s body ({e}), which a --body-only fail records; re-run",
                c.pr
            ))
        })?;
        body_mark(&body) + " "
    } else {
        String::new()
    };
    let desc = json::head(&format!("{vslug}: {mark}{}", c.vnote), DESC_MAX).to_string();
    if let Err(e) = c.op("pr-post-status", &[], &[&sha, state, review, &desc]) {
        // gate: al-verdict-gate
        return fail(
            "validate",
            format!("could not post the {review} status on {at}: {e}"),
        );
    }
    // The item keeps the verdict too, the record fleet-sessions' pr_wait reads (src/sessions/proof.rs validate_hold); the gate reads only the status.
    let sets = [
        format!("verdict={verdict}"),
        format!("verdict_head={sha}"),
        format!("note={}", c.vnote),
    ];
    if c.aq(&["set", &vslug, &sets[0], &sets[1], &sets[2]]).rc != 0 {
        eprintln!("validate: could not record the verdict on {vslug}");
    }
    println!("validate: posted {review} {verdict} on {at} for {vslug}");
    if verdict != "fail" {
        return Ok(());
    }
    failed(c, &vslug, at, poll)
}

/// The live item that owns the PR over the author item, by agent-queue's one owner rule (owner-check --twin,
/// src/queue/owners.rs), and its state; None when the author owns it or the queue cannot say. ar-11167 and the
/// item adopt-prs filed for its PR .dotfiles#6832 each had a validate item fail the same head, and each fail
/// sent its own author back, so the PR had two authors again (ar-11516). The bool: whether it goes back to the
/// queue, which only the author or an owner in review does.
fn findings_owner(c: &Ctx) -> (String, bool) {
    match pr_owner_over(c) {
        Some((owner, state)) => (owner, state == "review"),
        None => (c.item.clone(), true),
    }
}

/// owner-check's OWNED row for the PR: the owning item and its state.
fn pr_owner_over(c: &Ctx) -> Option<(String, String)> {
    let r = c.aq(&[
        "owner-check",
        "--self",
        &c.item,
        "--twin",
        "--pr",
        &c.pr_ref,
    ]);
    if r.rc != 3 {
        return None; // mechanism: owner-check's OWNED exit
    }
    let line = r.out.lines().next()?;
    let mut cells = line.split('\t').skip(1);
    Some((cells.next()?.to_string(), cells.next()?.to_string()))
}

/// The PR out of the merge queue before the requeue, so the author's next session can push its fix (GH006); the
/// text is what the author must know when the PR is not out, empty on a forge with no merge queue.
fn dequeue(c: &Ctx, vslug: &str, poll: u64) -> String {
    let pr = &c.pr;
    if c.fj.is_empty() {
        let poll = poll.to_string();
        let flags = [
            "--base",
            c.base.as_str(),
            "--failed-by",
            vslug,
            "--poll",
            &poll,
        ];
        // Shown: its stderr says what it took off the PR.
        let r = c.op_shown("pr-dequeue", &flags, &[]);
        if r.rc == 0 {
            r.out.trim_end_matches('\n').to_string()
        } else {
            format!("#{pr} can still merge, since its dequeue did not run: take it out of the merge queue by hand")
        }
    } else {
        String::new()
    }
}

/// The PR out of the merge queue, its owner back in the queue with the findings, and the landing stopped: the author
/// item, else the item that owns the PR over it (pr_owner_over), sent back only from review, so one author works the
/// findings.
fn failed(c: &Ctx, vslug: &str, at: &str, poll: u64) -> Gate {
    let pr = &c.pr;
    let left = dequeue(c, vslug, poll);
    let left_note = if left.is_empty() {
        String::new()
    } else {
        format!("; {left}")
    };
    let clears = if c.body_only {
        " (the PR body alone: edit it and re-run agent-land, no new head needed)"
    } else {
        ""
    };
    let note = format!(
        "note=validation failed on #{pr} at {at} ({vslug}): {}{clears}{left_note}",
        c.vnote
    );
    let (item, requeue) = findings_owner(c);
    let item = &item;
    let mut back = c.aq_do(&["set", item, &note]);
    if requeue {
        back = back.and_then(|()| c.aq_do(&["move", item, "queued"]));
    }
    if let Err(e) = back {
        // gate: al-verdict-gate
        return fail(
            "validate",
            format!(
                "{vslug} failed #{pr}, and {item} could not go back to the queue: {e}{left_note}"
            ),
        );
    }
    let where_ = if requeue { "back in the queue" } else { "live" };
    let own = if *item == c.item {
        String::new()
    } else {
        format!(" (it owns #{pr} over {}, which stays as it is)", c.item)
    };
    let stands = if left.is_empty() {
        format!("#{pr} stays open")
    } else {
        left
    };
    eprintln!("agent-land: validate failed: {vslug} failed #{pr} on {at}; {stands} and {item} is {where_} with its findings{own}");
    c.land_failed("validate", &format!("{vslug} failed it"));
    Err(Stop::Exit(1)) // mechanism: a landing's failed-step exit
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    #[test]
    fn only_a_github_workflow_change_waits_on_a_second_agent() {
        let mut c = Ctx::default();
        assert_eq!(
            workflow_why(&c, "a\n.github/workflows/ci.yml"),
            Some(WORKFLOW)
        );
        assert_eq!(workflow_why(&c, "docs/.github/workflows/ci.yml"), None);
        c.fj = "h/o/r".into();
        assert_eq!(workflow_why(&c, ".github/workflows/ci.yml"), None);
    }

    #[test]
    fn the_newest_review_status_is_the_highest_id_else_the_first_listed() {
        let got = |s: &str| newest(&v(s), "r").map(|(s, d)| format!("{s} {d}"));
        let two = r#"[{"id":1,"context":"r","state":"failure","description":"a"},{"id":2,"context":"r","status":"success","description":"b"},{"id":3,"context":"x","state":"error"}]"#;
        assert_eq!(got(two).as_deref(), Some("success b"));
        let plain = r#"[{"context":"r","state":"success"},{"context":"r","state":"failure"}]"#;
        assert_eq!(got(plain).as_deref(), Some("success "));
        assert_eq!(got("[]"), None);
    }

    #[test]
    fn a_split_items_validate_item_is_the_newest_filed_for_this_pr() {
        let it = |slug: &str, pr: &str, at: &str| {
            v(&format!(
                r#"{{"slug":"{slug}","review_pr":"{pr}","queued":"{at}"}}"#
            ))
        };
        let all = [
            it("validate-i-11111111", "O/r#7", "2026-01-01"),
            it("validate-i-22222222", "o/r#7", "2026-01-02"),
            it("validate-i-33333333", "o/other#7", "2026-01-03"),
            it("validate-j-44444444", "o/r#7", "2026-01-04"),
        ];
        assert_eq!(
            filed_for(&all, "validate-i-", "o/r#7"),
            "validate-i-22222222"
        );
        assert_eq!(filed_for(&all, "validate-i-", "7"), "validate-i-33333333");
        assert_eq!(filed_for(&all, "validate-i-", "o/r#8"), "");
    }

    #[test]
    fn a_session_that_worked_the_item_is_named() {
        let c = Ctx {
            it: v(r#"{"sessions":"aa bb"}"#),
            ..Ctx::default()
        };
        assert_eq!(worked_item(&c, "cc bb"), Some("bb"));
        assert_eq!(worked_item(&c, "b"), None);
        assert_eq!(head_of("validate-a-b-1234abcd"), "1234abcd");
    }

    #[test]
    fn the_sample_is_the_cksum_programs() {
        // printf 'review:a\n' | cksum
        assert_eq!(sample("a"), Ok(235_584_747));
    }
}
