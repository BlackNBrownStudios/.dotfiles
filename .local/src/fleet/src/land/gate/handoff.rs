//! A merge step that failed: the re-land item a validated PR leaves when its author item waits on an unrelated ask, and
//! the exit.

use super::ctx::{cut, last, opt, text, Ctx};
use super::{fail, Gate, Stop};

/// The merge failed (`agent-land store pr-merge`, or the PR does not read MERGED after it).
pub fn failed(c: &Ctx, why: &str) -> Gate {
    reland(c, why);
    // gate: none
    fail("merge", why)
}

/// The merge queue read the PR conflicting with the base (pr-merge status 3: mergeable CONFLICTING with auto-merge set,
/// which GitHub never enqueues, or a merge_conflict removal). It exits 3 as queue_conflict does, so the session merges the
/// base in and re-runs, never a re-run of an exit 1 (#6095, ar-10224).
pub fn conflicted(c: &Ctx, why: &str) -> Gate {
    reland(c, why);
    eprintln!("agent-land: {why}");
    c.land_failed("conflict", why);
    Err(Stop::Exit(3)) // mechanism: agent-land's merge-conflict exit
}

/// The merge queue entry was removed by hand (pr-merge status 7). It exits 7, never the 1 of a queue timeout, so a
/// retry loop does not enqueue the PR again against the person's hold; the re-run is the person's call.
/// No `reland`, on purpose: a land-step item would re-enqueue the PR the person just took out.
pub fn hand_removed(c: &Ctx, why: &str) -> Gate {
    eprintln!("agent-land: {why}");
    c.land_failed("merge", why);
    Err(Stop::Exit(crate::land::queue::HAND_REMOVED))
}

/// On a validate pass (`--verdict pass`) whose author item waits on an unrelated ask (queued/ with an `ask:` hold),
/// dispatch starts nothing on it until the answer, so nobody would re-land the PR (#5930 / ar-9054 idled 24h, ar-10109):
/// queue a high-priority land-step item (land-<item>-<head8>, admitted by caller_land and land-step, recognized by
/// agent-queue owner-check --land-steps and fleet-bench prs) to re-land it, without touching the author's wait. A closed
/// PR or an author not waiting on an ask (review/ gets own_parked_pr once the validate item closes) queues nothing.
fn reland(c: &Ctx, why: &str) {
    if c.verdict != "pass" || why.contains("was closed while in") {
        return;
    }
    let (item, pr_ref) = (&c.item, &c.pr_ref);
    let Some(cur) = c.show(item) else {
        eprintln!("validate: could not read {item}'s state after merge failed, so no re-land item was queued");
        return;
    };
    if text(&cur, "state") != "queued"
        || !fleet_store::queue::gatetag::leads_with(&text(&cur, "hold"), "ask")
    {
        return;
    }
    let project = text(&cur, "project");
    if project.is_empty() {
        eprintln!(
            "validate: {item} is held on an ask with no project, so no re-land item was queued"
        );
        return;
    }
    let slug = format!("land-{item}-{}", cut(&c.head));
    let title = format!("Land {pr_ref}: re-land after merge failure ({item})");
    let brief = brief(c, &slug, why);
    let mut args = vec!["add", "--project", &project, "--priority", "high"];
    args.extend([
        "--from",
        "auto:validate",
        "--slug",
        &slug,
        "--title",
        &title,
        "--",
        &brief,
    ]);
    let r = c.aq_with(&args, &[("AGENT_QUEUE_START", "0")]);
    match r.rc {
        0 => println!("validate: {item} is held on an ask, so queued {slug} to re-land {pr_ref}"),
        5 => println!("validate: {item} is held on an ask; {slug} filed on the {project} board to re-land {pr_ref}"),
        _ if format!("{}{}", r.out, r.err).contains("already in the queue") => {
            println!("validate: {slug} already exists, so no second re-land item was queued for {pr_ref}");
        }
        _ => eprintln!("validate: {item} is held on an ask, and could not queue {slug} to re-land {pr_ref} ({})", last(&r)),
    }
}

/// The re-land item's brief.
fn brief(c: &Ctx, slug: &str, why: &str) -> String {
    let (pr, item, pr_ref, at) = (&c.pr, &c.item, &c.pr_ref, cut(&c.head));
    // --repo only redirects gh: a Forgejo PR is re-landed from a checkout of its repo.
    let repo = c.nwo().filter(|_| c.fj.is_empty()).unwrap_or("");
    let mut again = format!("agent-land {pr}{} --item {item}", opt(" --repo ", repo));
    if !c.plan.is_empty() {
        let quoted = c.phase.replace('\'', "'\\''");
        again += &format!(" --plan {}", c.plan);
        if !quoted.is_empty() {
            again += &format!(" --phase '{quoted}'");
        }
    }
    if c.partial {
        again += " --partial";
    }
    let checkout = if c.fj.is_empty() {
        format!("gh pr checkout {pr}{}", opt(" -R ", repo))
    } else {
        let of = c.repo_named();
        format!("from a checkout of {of}: git fetch {} pull/{pr}/head && git checkout --detach FETCH_HEAD", c.remote)
    };
    let me = fleet_base::var("AGENT_QUEUE_ITEM");
    let me = if me.is_empty() {
        "validate"
    } else {
        me.as_str()
    };
    format!(
        "PR {pr_ref} passed validation ({me} at {at}), but its merge failed: {why}
Its author item {item} waits on an unrelated ask, so this item owns re-landing {pr_ref}.

1. Work on PR {pr_ref}'s own branch ({checkout}; when another worktree has the branch, work in that one).
2. If the merge_group failure was a flake or pod kill (no code fault on the PR), re-run `{again}` (no --verdict: the validate pass status is already on {at}). If it is a real red or conflict, fix it on the PR's branch, push, and run `{again}`.
3. Once {pr_ref} is merged (or a new validate item is queued for a new head), run `agent-queue move {slug} done --status ok --why \"re-landed {pr_ref} for {item}\"` and wind down."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_brief_names_the_command_that_lands_the_pr_again() {
        let mut c = Ctx {
            pr: "7".into(),
            pr_ref: "o/r#7".into(),
            item: "i".into(),
            head: "0123456789".into(),
            remote: "origin".into(),
            plan: "/p.md".into(),
            phase: "it's done".into(),
            partial: true,
            ..Ctx::default()
        };
        let b = brief(&c, "land-i-01234567", "red");
        assert!(
            b.contains(
                "`agent-land 7 --repo o/r --item i --plan /p.md --phase 'it'\\''s done' --partial`"
            ),
            "{b}"
        );
        assert!(b.contains("(gh pr checkout 7 -R o/r;"), "{b}");
        c.fj = "h/o/r".into();
        let b = brief(&c, "land-i-01234567", "red");
        assert!(b.contains("`agent-land 7 --item i --plan"), "{b}");
        assert!(
            b.contains("from a checkout of o/r: git fetch origin pull/7/head"),
            "{b}"
        );
    }
}
