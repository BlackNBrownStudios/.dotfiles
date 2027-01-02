//! Whether the PR waits on a second agent, and on whose verdict: the factory definition's land rules (`factory::LAND`,
//! `.local/src/docs/factory.md`) say which ready head goes to review, and one that does merges only on a pass from a
//! validate item's session (`review` posts it). The proof is that status on the commit, never a line the author writes.

use agent_core::factory::{Factory, Facts, Route, WorkLevel, DONE, LAND, LAND_READY, REVIEW};

use super::ctx::{cut, git, last, text, Ctx};
use super::review::{self, covers, head_of, live, own_validate, reread, reviews, worked_item};
use super::{fail, Gate, Stop};
use crate::ancestry::{is_ancestor, merges_clean};
use crate::dispatch::stage::{validate_slug, verb, worker_slug};
use crate::judge;
use crate::kept::Tool;
use crate::land::protected::Ask;
use crate::land::verdict::{hold_by, marked, By, Hold};
use fleet_base::json::Value;

/// `fleet-dispatch validate`, which files the validate item and starts its session.
const FILE: Tool = Tool::new("fleet-dispatch validate", verb);

/// The landing waits on a second agent's review.
const VALIDATE_WAIT: i32 = 5; // mechanism: agent-land's own exit, read by one-shot and the validate item's session

/// The protected-gate op's exit when the human has not said yes (land/protected.rs): no fault, so none is recorded.
pub const HUMANS_TURN: i32 = 3; // mechanism: that op's own exit

pub fn gate(c: &mut Ctx, def: &Factory) -> Gate {
    let (why, mut facts) = why(c, def)?;
    let Some(why) = why else {
        return Ok(());
    };
    let target = route(c, def, &mut facts, &mut Seen::default())?
        .stage
        .clone();
    if target != REVIEW {
        return other_worker(c, def, &target, &why, &facts);
    }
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
            judged(c, &vslug, vit, &v, &why)?;
            super::stage::after_review(c, def)?;
            return passed(c, def, &mut facts);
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
    if let Err(e) = file(c, &vslug, &why, REVIEW, &facts) {
        // gate: al-validate-gate
        return fail("validate", format!("#{pr} needs a second agent's review ({why}), and its validate item could not be filed: {e}"));
    }
    wait(c, &format!("#{pr} needs a second agent's review ({why}), so it merges only on a pass: queued {vslug}, whose session reviews it and lands it on a pass"))
}

fn other_worker(c: &Ctx, def: &Factory, target: &str, why: &str, facts: &Facts) -> Gate {
    if super::stage::continue_workers(c, def)? {
        return Ok(());
    }
    let slug = worker_slug(target, &c.item, &c.head);
    file(c, &slug, why, target, facts).or_else(|e| fail("stage", e))?;
    wait(
        c,
        &format!("#{} waits on factory stage {target}: {slug}", c.pr),
    )
}

/// Why this PR waits on a second agent, by the land rule a ready head the review has not passed takes; None, said,
/// when that rule lands it. With the facts it was judged on.
fn why(c: &Ctx, def: &Factory) -> Gate<(Option<String>, Facts)> {
    let pr = &c.pr;
    let files = c.files_read().or_else(|e| {
        // gate: al-validate-gate
        fail("validate", format!("could not read #{pr}'s changed files ({e}), so whether its work is critical is unknown; re-run"))
    })?;
    let policy = judge::policy(&c.land_bin);
    let asks = agent_core::asks::root();
    let Some((level, evidence)) = judge::work_level(&policy, &asks, &c.it.to_json(), &files) else {
        // gate: al-validate-gate
        return fail("validate", format!("could not read the ask policy (ask-judge.conf PROMPT), so whether #{pr} is critical is unknown"));
    };
    let work_level = match level.as_str() {
        "repo" => WorkLevel::Repo,
        "fleet" => WorkLevel::Fleet,
        "critical" => WorkLevel::Critical,
        // gate: al-validate-gate
        _ => {
            return fail(
                "validate",
                format!("the ask policy gave #{pr} work level {level:?}, which no land rule reads"),
            )
        }
    };
    let mut facts = Facts {
        work_level: Some(work_level),
        paths: files.lines().map(str::to_string).collect(),
        reviewed: Some(false),
        verdict: Some(LAND_READY.into()),
        ..c.gate_facts()
    };
    let mut seen = Seen::default();
    let rule = route(c, def, &mut facts, &mut seen)?;
    if rule.stage == DONE {
        println!("validate: {level} work, no second agent needed");
        return Ok((None, facts));
    }
    // A rule to a stage that names a fact gives it: the evidence, the label, the share.
    let mut why = rule
        .why
        .clone()
        .unwrap_or_else(|| "the factory definition's land rules send it to review".into());
    let reads = rule.when.reads();
    if reads.iter().any(|k| k == "work_level") {
        why = format!("{why}: {evidence}");
    }
    if let Some(label) = seen
        .label
        .filter(|_| reads.iter().any(|k| k == "gate_label"))
    {
        why = format!("{why}: {label}");
    }
    if let Some(n) = rule.when.sample {
        why = format!("{why}, one in {n}");
    }
    Ok((Some(why), facts))
}

/// A rule that lands an unproven run with no review: refused, so a definition that names no rule for `unproven`
/// fails closed rather than landing a free model's work unread.
fn lands_unproven(rule: &Route, facts: &Facts) -> bool {
    rule.stage != REVIEW && facts.unproven == Some(true) && facts.reviewed != Some(true)
}

/// What a rule read that the landing reads only when a rule names it: the label gate-guard names, when the PR has it.
#[derive(Default)]
struct Seen {
    label: Option<String>,
}

/// The land rule FACTS take, reading the label and the item's draw only when a rule names them, as each is a call. A
/// rule to a stage agent-land does not run (neither review nor done) stops the landing.
fn route<'a>(c: &Ctx, def: &'a Factory, facts: &mut Facts, seen: &mut Seen) -> Gate<&'a Route> {
    let pr = &c.pr;
    let rules = def.stages.get(LAND).map_or(&[][..], |s| s.to.as_slice());
    for r in rules {
        let reads = r.when.reads();
        if facts.gate_label.is_none() && reads.iter().any(|k| k == "gate_label") {
            seen.label = review::gate_label(c).or_else(|e| unknown(pr, &e))?;
            facts.gate_label = Some(seen.label.is_some());
        }
        if facts.draw.is_none() && r.when.sample.is_some() {
            facts.draw = Some(review::sample(&c.item).or_else(|e| unknown(pr, &e))?);
        }
        if !r.when.holds(facts) {
            continue;
        }
        if lands_unproven(r, facts) {
            // gate: al-validate-gate
            return fail("validate", format!("#{pr} is the run of a free model model-lane has not promoted for its class ({}), and no land rule in the factory definition sends it to review", c.of("trainee")));
        }
        return Ok(r);
    }
    // gate: al-validate-gate
    fail(
        "validate",
        format!("no land rule in the factory definition takes #{pr}"),
    )
}

/// A fact the land rules read could not be.
fn unknown<T>(pr: &str, e: &str) -> Gate<T> {
    // gate: al-validate-gate
    fail(
        "validate",
        format!("{e}, so whether #{pr} waits on a second agent is unknown; re-run"),
    )
}

/// A head the review passed goes on when the land rules send a reviewed head to done.
fn passed(c: &Ctx, def: &Factory, facts: &mut Facts) -> Gate {
    facts.reviewed = Some(true);
    let rule = route(c, def, facts, &mut Seen::default())?;
    if rule.stage == DONE {
        return Ok(());
    }
    // gate: al-validate-gate
    fail("validate", format!("#{}'s review passed, but the factory definition's land rules send a reviewed head to {}, not {DONE}", c.pr, rule.stage))
}

/// A PR that changes a file `.config/agent-ask/protected-files.md` names merges only on the human's own yes, whatever
/// else holds it (`land/protected.rs`, which posts the ask).
pub fn protected(c: &Ctx) -> Gate {
    let names = [c.bare_ref(), c.of("project"), protected_list(c)];
    let r = c.protected_gate(&protected_ask(c, &names), &[]);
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

/// The protected-file ask of this landing; NAMES are its PR's ref, its project and the list. The ask is found again
/// by the ref, so it is the bare one: an adopted PR's host prefix asked the human about one PR twice (ar-13537).
fn protected_ask<'a>(c: &'a Ctx, [pr_ref, project, list]: &'a [String; 3]) -> Ask<'a> {
    let [n, repo, fj, _] = c.own();
    Ask {
        of: [n, repo, fj, pr_ref],
        token: &c.token,
        base: &c.base,
        remote: &c.remote,
        item: &c.item,
        project,
        list,
    }
}

/// The list of protected files: the running agent-land's, for either repo's PR.
pub fn protected_list(c: &Ctx) -> String {
    format!("{}/../../.config/agent-ask/protected-files.md", c.land_bin)
}

/// This session is the validate item's.
fn reviewing(c: &Ctx) -> bool {
    fleet_base::var("AGENT_QUEUE_ITEM").starts_with(&validate_slug(&c.item, ""))
}

/// This session is the author's unless it is the validate item's: on the item now, so a later verdict from it reads as
/// the author's (a hand start may not have claimed it yet). A lander that is not the item's worker is not the author
/// (ar-8585).
fn claim(c: &mut Ctx) -> Gate {
    if fleet_base::var("CLAUDE_CODE_SESSION_ID").is_empty() || reviewing(c) || c.other_session() {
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
fn file(c: &Ctx, vslug: &str, why: &str, target: &str, facts: &Facts) -> Result<(), String> {
    let mut args = vec!["validate", &c.item, "--pr", &c.pr_ref, "--head", &c.head];
    let facts = facts.json()?;
    args.extend(["--why", why, "--stage", target, "--facts", &facts]);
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
    if target == REVIEW {
        c.aq_do(&["set", &c.item, &format!("validate={vslug}")])
    } else {
        c.aq_do(&["set", &c.item, &format!("factory_next={vslug}")])
    }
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

/// Whether the fail on SHA, VSLUG's head, holds on HEAD, which `covers` already read as SHA plus git's own merges of the
/// base alone. A fail on the body alone holds while the body reads as it did; one a review of another PR posted holds
/// only while HEAD is SHA itself.
fn ruled(c: &Ctx, (vslug, vit): (&str, &Value), sha: String, desc: String) -> Gate<Posted> {
    let by = by(
        &desc,
        vslug,
        &text(vit, "review_pr"),
        &c.pr_ref.to_lowercase(),
        c.head.starts_with(head_of(vslug)),
    );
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
    let fix = match hold_by(&desc, &body, by) {
        Hold::Holds => "a new head",
        Hold::HoldsBody => "an edit of the PR body (or a new head)",
        Hold::Moved => {
            println!("validate: the fail on {} came from a review of another PR, and #{} moved on (head {}), so it no longer holds", cut(&sha), c.pr, cut(&c.head));
            // Its item ruled on that other PR and gives way to a new one; ours with no verdict yet still reviews this PR.
            let gone = text(vit, "verdict") == "fail";
            return Ok(if gone { Posted::Stale } else { Posted::None });
        }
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

/// Whose review posted the fail DESC on VSLUG's head: another PR's when the status names another validate item (a commit
/// two PRs share) or VSLUG records a REVIEW_PR other than OURS. EXACT: the head that would merge is that commit.
fn by(desc: &str, vslug: &str, review_pr: &str, ours: &str, exact: bool) -> By {
    // One that names no item at all is not read as another PR's: it stays as `hold` reads it.
    let other = desc.split_once(": ").is_some_and(|(slug, _)| slug != vslug);
    if other || !review_pr.is_empty() && !reviews(review_pr, ours) {
        return By::OtherPr { exact };
    }
    By::Ours
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::calls::Script;

    /// One PR has one ask under both spellings of its ref (ar-13537).
    #[test]
    fn a_host_prefixed_pr_asks_by_its_bare_ref() {
        for pr_ref in ["git.example/o/r#7", "o/r#7"] {
            let c = Ctx {
                pr_ref: pr_ref.into(),
                ..Ctx::default()
            };
            let names = [c.bare_ref(), String::new(), String::new()];
            assert_eq!(protected_ask(&c, &names).of[3], "o/r#7");
        }
    }

    #[test]
    fn a_fail_is_another_prs_when_it_names_another_item_or_pr() {
        let (ours, vslug) = ("o/r#5", "validate-a-01234567");
        let mine = format!("{vslug}: missing test");
        assert_eq!(by(&mine, vslug, "o/r#5", ours, false), By::Ours);
        assert_eq!(by(&mine, vslug, "", ours, false), By::Ours);
        let theirs = "validate-b-89abcdef: missing test";
        assert_eq!(
            by(theirs, vslug, "o/r#5", ours, false),
            By::OtherPr { exact: false }
        );
        assert_eq!(
            by(&mine, vslug, "o/mirror#5", ours, true),
            By::OtherPr { exact: true }
        );
        // NEGATIVE CONTROL: a fail that names no item keeps holding as before
        assert_eq!(by("missing test", vslug, "o/r#5", ours, false), By::Ours);
        // a merge-only head no longer carries another PR's fail, where it still carries this PR's own
        assert_eq!(
            hold_by(theirs, "", by(theirs, vslug, "o/r#5", ours, false)),
            Hold::Moved
        );
        assert_eq!(
            hold_by(&mine, "", by(&mine, vslug, "o/r#5", ours, false)),
            Hold::Holds
        );
    }

    fn to(stage: &str) -> Route {
        Route {
            stage: stage.into(),
            when: Default::default(),
            why: None,
        }
    }

    #[test]
    fn an_unproven_run_never_lands_unreviewed() {
        let on = |unproven, reviewed| Facts {
            unproven,
            reviewed,
            ..Facts::default()
        };
        assert!(lands_unproven(&to(DONE), &on(Some(true), Some(false))));
        assert!(lands_unproven(&to("audit"), &on(Some(true), Some(false))));
        // NEGATIVE CONTROL: to review, after a pass, a promoted run, or an unread fact, it is no hit
        assert!(!lands_unproven(&to(REVIEW), &on(Some(true), Some(false))));
        assert!(!lands_unproven(&to(DONE), &on(Some(true), Some(true))));
        assert!(!lands_unproven(&to(DONE), &on(Some(false), Some(false))));
        assert!(!lands_unproven(&to(DONE), &on(None, Some(false))));
    }

    /// The land rules TO, over the public fixture's other stages.
    fn rules(to: Vec<Route>) -> Factory {
        let mut def = agent_core::factory::load(&agent_core::stages::fixture_dir(), None)
            .unwrap()
            .factory;
        def.stages.get_mut(LAND).unwrap().to = to;
        def
    }

    /// The stage DEF sends PR 42 of item ship to, or the cause it stopped on.
    fn routed(def: &Factory, facts: &mut Facts) -> String {
        let c = Ctx {
            pr: "42".into(),
            item: "ship".into(),
            land_bin: "/bin".into(),
            ..Ctx::default()
        };
        match route(&c, def, facts, &mut Seen::default()) {
            Ok(r) => r.stage.clone(),
            Err(Stop::Fail("validate", why)) => why,
            Err(other) => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_human_only_label_is_read_only_when_a_rule_names_it() {
        let mut label = to(REVIEW);
        label.when.gate_label = Some(true);
        let def = rules(vec![label, to(DONE)]);
        for (labels, stage) in [("bug human-only", REVIEW), ("bug", DONE)] {
            let s = Script::new();
            s.ok("pr-view", labels)
                .ok("gate-guard label", "human-only\n");
            assert_eq!(routed(&def, &mut Facts::default()), stage);
        }
        // labels it cannot read are no "no label"
        let s = Script::new();
        s.on("pr-view", 1, "", "down\n");
        let why = routed(&def, &mut Facts::default());
        assert!(why.starts_with("could not read #42's labels (down), so whether #42 waits on a second agent is unknown"), "{why}");
        drop(s);
        let s = Script::new();
        assert_eq!(routed(&rules(vec![to(DONE)]), &mut Facts::default()), DONE);
        assert!(s.log().is_empty());
    }

    #[test]
    fn a_sampled_rule_takes_the_items_whose_draw_is_a_multiple() {
        let mut one_in = to(REVIEW);
        one_in.when.sample = std::num::NonZeroU32::new(4);
        let def = rules(vec![one_in, to(DONE)]);
        for (draw, stage) in [("8 12\n", REVIEW), ("9 12\n", DONE)] {
            let s = Script::new();
            s.ok("cksum", draw);
            assert_eq!(routed(&def, &mut Facts::default()), stage);
            assert_eq!(s.count("cksum"), 1);
        }
    }

    #[test]
    fn a_pr_no_rule_takes_and_an_unproven_run_to_done_stop() {
        let _s = Script::new();
        let why = routed(&rules(vec![]), &mut Facts::default());
        assert_eq!(why, "no land rule in the factory definition takes #42");
        let mut unproven = Facts {
            unproven: Some(true),
            ..Facts::default()
        };
        let why = routed(&rules(vec![to(DONE)]), &mut unproven);
        assert!(
            why.starts_with("#42 is the run of a free model model-lane has not promoted"),
            "{why}"
        );
    }

    #[test]
    fn a_passed_review_goes_on_only_when_the_rules_send_a_reviewed_head_to_done() {
        let _s = Script::new();
        let c = Ctx {
            pr: "42".into(),
            ..Ctx::default()
        };
        let mut reviewed = to(DONE);
        reviewed.when.reviewed = Some(true);
        let def = rules(vec![reviewed, to(REVIEW)]);
        assert_eq!(passed(&c, &def, &mut Facts::default()), Ok(()));
        let Err(Stop::Fail("validate", why)) =
            passed(&c, &rules(vec![to(REVIEW)]), &mut Facts::default())
        else {
            panic!("a reviewed head sent to review again went on");
        };
        assert!(why.starts_with("#42's review passed, but"), "{why}");
    }
}
