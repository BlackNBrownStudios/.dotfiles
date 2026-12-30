//! Whether the PR waits on a second agent, and on whose verdict: critical work, a workflow change, a human-only label or
//! a sampled tier-3 item merges only on a pass from a validate item's session (`review` posts it). The proof is that status on the commit, never a line the author writes.

use super::ctx::{cut, git, last, text, Ctx};
use super::review::{self, covers, head_of, live, own_validate, reread, worked_item};
use super::{fail, Gate, Stop};
use crate::ancestry::{is_ancestor, merges_clean};
use crate::dispatch::validate::{validate_slug, verb};
use crate::json::Value;
use crate::judge;
use crate::kept::Tool;
use crate::land::verdict::{hold, marked, Hold};

/// `fleet-dispatch validate`, which files the validate item and starts its session.
const FILE: Tool = Tool::new("fleet-dispatch validate", verb);

/// The landing waits on a second agent's review.
const VALIDATE_WAIT: i32 = 5; // mechanism: agent-land's own exit, read by one-shot and the validate item's session

/// The protected-gate op's exit when the human has not said yes (land/protected.rs): no fault, so none is recorded.
const HUMANS_TURN: i32 = 3; // mechanism: that op's own exit

pub fn gate(c: &mut Ctx) -> Gate {
    let Some(why) = why(c)? else {
        return Ok(());
    };
    claim(c)?;
    let pr = c.pr.clone();
    let Some(vslug) = own_validate(c) else {
        // gate: al-validate-gate
        return fail("validate", format!("could not read {}'s validate items, so whether #{pr} has one live is unknown; re-run", c.item));
    };
    let vit = Some(&vslug)
        .filter(|v| !v.is_empty())
        .and_then(|v| c.show(v));
    if let Some(vit) = &vit {
        let covered = covers(c, &c.head, head_of(&vslug));
        let got = if covered {
            posted(c, &vslug, vit)?
        } else {
            say_merged_by_hand(c, &vslug);
            Posted::None
        };
        if let Posted::Verdict(v) = got {
            return judged(c, &vslug, vit, &v, &why);
        }
        if live(vit) {
            if covered && !matches!(got, Posted::Stale) {
                return wait(c, &format!("#{pr} needs a second agent's review ({why}), so it waits on {vslug}; that session lands it on a pass"));
            }
            let moved = format!(
                "#{pr} moved on (head {}), which a new validate item reviews",
                cut(&c.head)
            );
            if c.aq(&["drop", &vslug, "--as", "duplicate", "--why", &moved])
                .rc
                != 0
            {
                eprintln!("validate: could not drop {vslug}, which reviews an older head of #{pr}");
            }
        }
    }
    let vslug = validate_slug(&c.item, &c.head);
    if let Err(e) = file(c, &vslug, &why) {
        // gate: al-validate-gate
        return fail("validate", format!("#{pr} needs a second agent's review ({why}), and its validate item could not be filed: {e}"));
    }
    wait(c, &format!("#{pr} needs a second agent's review ({why}), so it merges only on a pass: queued {vslug}, whose session reviews it and lands it on a pass"))
}

/// Why this PR waits on a second agent; None, said, when it does not.
fn why(c: &Ctx) -> Gate<Option<String>> {
    let pr = &c.pr;
    let files = c.files_read().or_else(|e| {
        // gate: al-validate-gate
        fail("validate", format!("could not read #{pr}'s changed files ({e}), so whether its work is critical is unknown; re-run"))
    })?;
    let policy = judge::conf(
        "PROMPT",
        &format!("{}/../../.config/agent-ask/policy.md", c.land_bin),
    );
    let asks = agent_core::asks::root();
    let Some((level, evidence)) = judge::work_level(&policy, &asks, &c.it.to_json(), &files) else {
        // gate: al-validate-gate
        return fail("validate", format!("could not read the ask policy (ask-judge.conf PROMPT), so whether #{pr} is critical is unknown"));
    };
    if level == "critical" {
        return Ok(Some(format!("critical: {evidence}")));
    }
    let why = review::why(c, &files).or_else(|e| {
        // gate: al-validate-gate
        fail(
            "validate",
            format!("{e}, so whether #{pr} waits on a second agent is unknown; re-run"),
        )
    })?;
    if why.is_none() {
        println!("validate: {level} work, no second agent needed");
    }
    Ok(why)
}

/// A PR that changes a file `.config/agent-ask/protected-files.md` names merges only on the human's own yes, whatever
/// else holds it (`land/protected.rs`, which posts the ask).
pub fn protected(c: &Ctx) -> Gate {
    let list = format!("{}/../../.config/agent-ask/protected-files.md", c.land_bin);
    let project = c.of("project");
    let mut flags = vec!["--base", &c.base, "--remote", &c.remote];
    flags.extend(["--item", &c.item, "--project", &project, "--list", &list]);
    let r = c.op_ran("protected-gate", &flags, &[]);
    // The ask card the op relays from agent-ask in an attended pane: a landing run by hand shows it.
    eprint!("{}", r.err);
    let said = r.out.trim_end_matches('\n');
    let why = if said.is_empty() {
        last(&r)
    } else {
        said.to_string()
    };
    match r.rc {
        0 => {
            println!("{why}");
            Ok(())
        }
        // gate: al-protected-gate
        HUMANS_TURN => fail("protected", why),
        _ => fail("protected-gate", why),
    }
}

/// This session is the validate item's.
fn reviewing(c: &Ctx) -> bool {
    crate::var("AGENT_QUEUE_ITEM").starts_with(&validate_slug(&c.item, ""))
}

/// This session is the author's unless it is the validate item's: on the item now, so a later verdict from it reads as
/// the author's (a hand start may not have claimed it yet). A lander that is not the item's worker is not the author
/// (ar-8585).
fn claim(c: &mut Ctx) -> Gate {
    if crate::var("CLAUDE_CODE_SESSION_ID").is_empty() || reviewing(c) || c.other_session() {
        return Ok(());
    }
    if c.aq(&["claim", &c.item]).rc != 0 {
        eprintln!("validate: could not record this session on {}", c.item);
    }
    if reread(c) {
        return Ok(());
    }
    // gate: al-validate-gate
    fail("validate", format!("could not re-read {}", c.item))
}

/// A review status that rules on the head that would merge.
struct Verdict {
    /// The commit it is on.
    sha: String,
    /// `success` or `failure`.
    state: String,
    desc: String,
    /// What clears it, when it is a fail.
    fix: &'static str,
}

/// What the review status on a validate item's head says for the head that would merge.
enum Posted {
    None,
    /// A fail that no longer holds, whose item gives way to a new one.
    Stale,
    Verdict(Verdict),
}

fn posted(c: &Ctx, vslug: &str, vit: &Value) -> Gate<Posted> {
    let vhead = head_of(vslug);
    let Ok(sha) = git(&[
        "rev-parse",
        "--verify",
        "-q",
        &format!("{vhead}^{{commit}}"),
    ]) else {
        // gate: al-validate-gate
        return fail(
            "validate",
            format!("{vslug} names {vhead}, a commit this checkout cannot read"),
        );
    };
    let got = review::status(c, &sha).or_else(|e| {
        // gate: al-validate-gate
        fail(
            "validate",
            format!(
                "could not read the {} status on {} ({e}); re-run",
                c.review,
                cut(&sha)
            ),
        )
    })?;
    Ok(match got {
        Some((state, desc)) if state == "failure" => ruled(c, (vslug, vit), sha, desc)?,
        Some((state, desc)) if state == "success" => Posted::Verdict(Verdict {
            sha,
            state,
            desc,
            fix: "",
        }),
        _ => Posted::None,
    })
}

/// A verdict on the reviewed head, read: a pass from a session that did not work the author item goes on.
fn judged(c: &Ctx, vslug: &str, vit: &Value, verdict: &Verdict, why: &str) -> Gate {
    let Verdict {
        sha,
        state,
        desc,
        fix,
    } = verdict;
    let (at, review, item) = (cut(sha), &c.review, &c.item);
    let Some(note) = desc.strip_prefix(&format!("{vslug}: ")) else {
        // gate: al-validate-gate
        return fail("validate", format!("the {review} status on {at} names no {vslug} (\"{desc}\"): a verdict comes from {vslug}'s session, by agent-land --verdict"));
    };
    let sessions = text(vit, "sessions");
    if sessions.is_empty() {
        return fail("validate", format!("{vslug} posted a {state} status, but no session worked it: a verdict comes from a second agent's session"));
    }
    if let Some(s) = worked_item(c, &sessions) {
        // gate: al-validate-gate
        return fail("validate", format!("{vslug} was worked by session {s}, which also worked {item}: the verdict must come from another agent"));
    }
    if state != "success" {
        return fail("validate", format!("{vslug} failed #{} on {at} ({note}): a fix is {fix}, which a new validate item reviews", c.pr));
    }
    println!("validate: pass from {vslug} on {at} ({why})");
    Ok(())
}

/// Files the validate item for this head and points the author item's validate: at it.
fn file(c: &Ctx, vslug: &str, why: &str) -> Result<(), String> {
    let mut args = vec!["validate", &c.item, "--pr", &c.pr_ref, "--head", &c.head];
    args.extend(["--why", why]);
    if !c.fj.is_empty() {
        args.extend(["--forgejo", &c.fj]);
    }
    // While this run is partial another open PR names the item (split refuses a full landing then), so its validate
    // session lands its PR partial too.
    if c.partial {
        args.push("--partial");
    }
    let r = FILE.call(&args[1..]).run();
    if r.rc != 0 {
        return Err(last(&r));
    }
    c.aq_do(&["set", &c.item, &format!("validate={vslug}")])
}

/// Exit 5 with the author's running item parked in review/, where it waits on the validate item's verdict, as
/// wait_handoff parks exit 6's. Left running, it read as worked while its session wound down or sat stopped (ar-9051);
/// in review, reap reads its open_pr: and own_parked_pr leaves the green PR to the validate item's session
/// (live_validate), whose landing takes it from review. A landing that is not the author's (the validate item's session,
/// or a lander or coordinator: other_session) leaves the item as it is, as does an item another writer moved during the
/// checks (`--if running`) or a done item taking another PR.
fn wait(c: &Ctx, why: &str) -> Gate {
    if !reviewing(c) && !c.other_session() {
        let r = c.aq(&["move", &c.item, "review", "--if", "running"]);
        if r.rc != 0 {
            eprintln!("validate: {} not parked in review: {}", c.item, last(&r));
        }
    }
    eprintln!("agent-land: {why}");
    Err(Stop::Exit(VALIDATE_WAIT))
}

/// HEAD descends from the head VSLUG reviews but merged the base with changes of its own (a conflict resolved by hand,
/// often the very fix a fail asked for), which is why `covers` turned the review down: said, so the new validate item
/// it gets reads as that (ar-11537).
fn say_merged_by_hand(c: &Ctx, vslug: &str) {
    let vhead = head_of(vslug);
    if is_ancestor(".", vhead, "HEAD") && !merges_clean(".", "HEAD", vhead, &c.onto()) {
        println!("validate: HEAD {} merged {} with changes of its own since {vhead}, so a new validate item reviews it", cut(&c.head), c.base);
    }
}

/// Whether the fail VSLUG posted on SHA holds on HEAD, which `covers` already read as SHA plus git's own merges of the
/// base alone. A fail on the body alone holds while the body reads as it did.
fn ruled(c: &Ctx, (vslug, vit): (&str, &Value), sha: String, desc: String) -> Gate<Posted> {
    let body = if marked(&desc) {
        review::body_now(c).or_else(|e| {
            // gate: al-validate-gate
            fail(
                "validate",
                format!(
                    "could not read #{}'s body, which {vslug}'s fail judged ({e}); re-run",
                    c.pr
                ),
            )
        })?
    } else {
        String::new()
    };
    let fix = match hold(&desc, &body) {
        Hold::Holds => "a new head",
        Hold::HoldsBody => "an edit of the PR body (or a new head)",
        Hold::Edited => {
            println!("validate: #{}'s body changed since {vslug} failed it, so a new validate item reviews it", c.pr);
            // A reviewer that has ruled will not look again: its item, when not closed yet, is dropped like an older
            // head's. One with no verdict was filed for the edited body, so the landing waits on it.
            let gone = text(vit, "verdict") == "fail";
            return Ok(if gone { Posted::Stale } else { Posted::None });
        }
    };
    let state = "failure".into();
    Ok(Posted::Verdict(Verdict {
        sha,
        state,
        desc,
        fix,
    }))
}
