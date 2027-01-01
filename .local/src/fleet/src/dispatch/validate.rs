//! `fleet-dispatch validate <slug> --pr <owner>/<repo>#<N> --head <sha> --why <text> [--forgejo
//! <host/owner/repo>] [--partial]`, native: agent-land's hand-off of a landing that needs a second
//! agent (validate gate: critical, gate-change or a tier-3 sample). It files `validate_slug`'s
//! item, a second agent's review of that head, whose session posts its verdict as the `review`
//! commit status by agent-land --verdict, which lands the PR on a pass. The item is `after:` the
//! author item and records that PR (--pr, its review_pr:), so while the PR is open its worktree is
//! cut from the PR's head in the PR's repo (hold_for, stack.rs), even once the author closed on
//! another PR. From auto:validate, so admission never holds it. One already live for the head is
//! left as it is; one closed with no verdict (its session died) is filed again. --partial is a PR
//! of a split item (another open PR names the item): the brief's agent-land lands it with
//! --partial, and with no --plan/--phase, which agent-land refuses beside it.
//!
//! `validate_slug` is the one name of a validate item, which a landing (`land::gate::review`) names it by too.

use super::sys::{call_ran, last_line, logline, queue, show, split_ref, TOOL};
use crate::dispatch::{key_text, shell_text};
use fleet_base::call::say;
use fleet_base::json::Value;

/// The bash verb's refusal of a call it cannot read: a shell's usage exit.
const EX_ARGS: i32 = 2; // mechanism: cmd_validate's `return 2`, which agent-land's validate gate reads

/// validate's arguments.
#[derive(Default)]
pub struct Ask {
    pub slug: String,
    pub pr: String,
    pub head: String,
    pub why: String,
    pub fj: String,
    pub partial: bool,
}

pub fn verb(args: &[String]) -> i32 {
    match parse(args) {
        Ok(a) => file(&a),
        Err(why) => {
            say(TOOL, &why);
            EX_ARGS
        }
    }
}

/// cmd_validate's arguments, or the line it refuses them with.
pub fn parse(args: &[String]) -> Result<Ask, String> {
    let Some((slug, mut rest)) = args.split_first().filter(|(s, _)| !s.is_empty()) else {
        return Err("validate: needs a slug".into());
    };
    let mut a = Ask {
        slug: slug.clone(),
        ..Ask::default()
    };
    while let Some((k, r)) = rest.split_first() {
        let slot = match k.as_str() {
            "--partial" => {
                a.partial = true;
                rest = r;
                continue;
            }
            "--pr" => &mut a.pr,
            "--head" => &mut a.head,
            "--why" => &mut a.why,
            "--forgejo" => &mut a.fj,
            _ => return Err(format!("validate: unknown argument: {k}")),
        };
        let Some((v, r)) = r.split_first() else {
            return Err(format!("validate: {k} needs a value"));
        };
        slot.clone_from(v);
        rest = r;
    }
    if !(agent_core::forge::pr_ref(&a.pr) && is_head(&a.head) && !a.why.is_empty()) {
        return Err(
            "validate: needs --pr <owner>/<repo>#<N>, --head <sha> and --why <text>".into(),
        );
    }
    Ok(a)
}

/// `^[0-9a-f]{8,40}$`
fn is_head(h: &str) -> bool {
    (8..=40).contains(&h.len()) && h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The review's tags: it lands the author's PR, so it needs the workflow scope when the author's item did.
fn tags(author: &Value) -> &'static str {
    if super::pace::has_tag(author, "needs:workflow-scope") {
        "validate needs:workflow-scope"
    } else {
        "validate"
    }
}

/// File the review item: 0 once filed or live already, 1 with the line saying why not.
fn file(a: &Ask) -> i32 {
    let Some(it) = show(&a.slug) else {
        say(TOOL, &format!("validate: no queue item {}", a.slug));
        return 1;
    };
    let vslug = validate_slug(&a.slug, &a.head);
    let prior = show(&vslug);
    let was = |k| prior.as_ref().map(|p| key_text(p, k)).unwrap_or_default();
    if crate::queue::store::ACTIVE.contains(&was("state").as_str()) {
        say(TOOL, &format!("validate: {vslug} is filed already"));
        return 0;
    }
    let task = brief(a, &vslug, &plan_land_args(&it));
    let project = shell_text(it.at("project"));
    let title = format!(
        "check(validate): {}, {}",
        a.slug,
        a.pr.rsplit_once('/').map_or(a.pr.as_str(), |(_, r)| r)
    );
    let mut words = vec![
        "add",
        "--project",
        &project,
        "--slug",
        &vslug,
        "--after",
        &a.slug,
        "--pr",
        &a.pr,
        "--priority",
        "high",
        "--tags",
        tags(&it),
        "--from",
        "auto:validate",
        "--title",
        &title,
    ];
    words.extend((prior.is_some() && asks_again(&was("verdict"))).then_some("--repeat"));
    let add = queue(&words).stdin(&task).env("AGENT_QUEUE_START", "0");
    let r = call_ran(add);
    if !r.ok() {
        let why = last_line(&r);
        say(TOOL, &format!("validate: could not queue {vslug}: {why}"));
        return 1;
    }
    logline(&format!(
        "queued {vslug}: {} needs a second agent ({})",
        a.pr, a.why
    ));
    say(TOOL, &format!("validate: queued {vslug}"));
    0
}

/// Whether a finished review of this head is filed again, as new work under its slug: once its fail
/// stopped holding (the validate gate's `ruled`), or when its session closed it with no verdict at
/// all, so no `review` status will ever come. Why: a review closed ok without ruling held its PR
/// unmergeable, every re-file refused as finished ok (ar-11744).
fn asks_again(verdict: &str) -> bool {
    matches!(verdict, "fail" | "")
}

/// validate-<item>-<head:0:8>, the second agent's review of <item>'s PR at <head>; given no head,
/// the prefix every head's name shares, ending in "-". Past 40 (agent-queue's slug cut), the item
/// part is cut at 24 and a hash of the whole item keeps two items apart; the head stays whole at
/// the end, where agent-land reads it back (vslug##*-). Why: an uncapped name pointed validate: at
/// no item, so a long item's verdict could not post (ar-6952).
pub fn validate_slug(item: &str, head: &str) -> String {
    let mut pre = format!("validate-{item}");
    if pre.chars().count() + 9 > 40 {
        let cut: String = pre.chars().take(24).collect();
        let cut = cut.strip_suffix('-').unwrap_or(&cut);
        pre = format!("{cut}-{}", hash6(item));
    }
    let head: String = head.chars().take(8).collect();
    format!("{pre}-{head}")
}

/// The first 6 hex of `sha1sum <<<"$1"`: the text's SHA-1 with the newline a here-string adds.
pub fn hash6(s: &str) -> String {
    fleet_base::sha1::hex(format!("{s}\n").as_bytes())[..6].to_string()
}

/// ` --plan <file> --phase '<line>'` when the item holds one open phase of a plan, else nothing.
pub fn plan_land_args(it: &Value) -> String {
    let (plan, ph) = (key_text(it, "plan"), key_text(it, "phases"));
    if plan.is_empty() || ph.is_empty() || !crate::queue::plan::is_label(&ph) {
        return String::new();
    }
    let open: Vec<Value> = crate::plans::phase_list(&plan)
        .into_iter()
        .filter(|p| p.at("state").as_str() == Some("open") && shell_text(p.at("n")) == ph)
        .collect();
    let [one] = open.as_slice() else {
        return String::new();
    };
    let name = shell_text(one.at("name"));
    if name.is_empty() {
        return String::new();
    }
    format!(" --plan {plan} --phase '{}'", name.replace('\'', r"'\''"))
}

/// The brief's command that reads Forgejo PR `n` of `fj` (host/owner/repo).
pub fn fj_pr_read(fj: &str, n: &str) -> String {
    let (host, repo) = fj.split_once('/').unwrap_or((fj, fj));
    format!(
        r#"`printf 'header = "Authorization: token %s"\n' "$(forgejo-token)" | curl -s -K - https://{host}/api/v1/repos/{repo}/pulls/{n} | jq '{{title, body, state, head: .head.ref, sha: .head.sha, base: .base.ref}}'`; the token goes in on curl's stdin, never its argv"#
    )
}

/// Steps 1 and 2 of the brief: how to reach the PR's head and read it. A Forgejo PR is read with
/// git and its API, since gh reads the GitHub mirror, whose same number is another PR
/// (validate-ar-6542-8475223e failed .dotfiles-private#5 so).
fn read_steps(a: &Ask) -> String {
    let ((repo, n), head, slug) = (split_ref(&a.pr), &a.head, &a.slug);
    if a.fj.is_empty() {
        return format!(
            "1. Work at the PR's head {head}. Your worktree is cut from it; if `git rev-parse HEAD` differs, run `gh pr checkout {n} -R {repo} --detach`.\n\
             2. Read what it was asked to do (`agent-queue show {slug}`) and the change (`gh pr view {n} -R {repo}`, `gh pr diff {n} -R {repo}`). Run /code-review high on it, and the tests that cover what it changed."
        );
    }
    let (fj, h) = (&a.fj, a.fj.split('/').next().unwrap_or(""));
    format!(
        "1. This PR is on Forgejo ({fj}), not GitHub: gh reads the GitHub mirror, whose #{n} is another PR, so use no gh here. Work at the PR's head {head}. Your worktree is cut from it; if `git rev-parse HEAD` differs, run `git fetch <remote> pull/{n}/head && git checkout --detach FETCH_HEAD`, where <remote> is this checkout's remote on {h} (`git remote -v`).\n\
         2. Read what it was asked to do (`agent-queue show {slug}`), its title, body and base branch ({}) and the change (`git fetch <remote> <base> && git diff <remote>/<base>...{head}`, with <base> that base branch). Run /code-review high on it, and the tests that cover what it changed.",
        fj_pr_read(fj, n)
    )
}

/// The review item's whole brief (item_brief passes it as it stands). `land` is the author's
/// plan_land_args, dropped for a partial landing.
pub fn brief(a: &Ask, vslug: &str, land: &str) -> String {
    let (pr, slug, why) = (&a.pr, &a.slug, &a.why);
    let (repo, n) = split_ref(pr);
    let (land, part) = if a.partial {
        ("", " --partial")
    } else {
        (land, "")
    };
    format!(
        "This is agent-queue item {vslug}: a review by a second agent of PR {pr}, the work of queue item {slug}, before it lands. It needs one ({why}), so agent-land merges it only on your pass, posted as the `review` commit status on its head. You did not write it: review it as a stranger, and do not fix it yourself; the author makes any fix.\n\n\
         {}\n\
         3. Judge the design too: does the diff fix the cause in the module that owns it, or special-case where it surfaced? A shortcut the PR body does not name, with the board row that replaces it, is a finding. Pass only when the diff does what its item asks, correctly, with no finding left unanswered; else fail.\n\
         4. From this worktree, run `agent-land {n} --repo {repo} --item {slug}{land}{part} --verdict <pass|fail> --note \"<what you checked, or the findings, on one line>\"`. It posts your verdict as the `review` status on the head (the only way to post it); on a pass it then merges the PR and closes {slug}, or puts the PR in its base's merge queue and exits 6 (dispatch closes {slug} once it merged; wait for nothing), on a fail it leaves the PR open and sends {slug} back to the queue with your note. Add `--body-only` to a fail when every finding is in the PR body's text and none is in the diff: the author then clears it by editing the body, with no new head.\n\
         5. Run `agent-queue move {vslug} done --status ok --why \"review verdict posted on PR {pr}, no PR of its own\"`, then wind down.\n",
        read_steps(a)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    const HEAD: &str = "0123456789abcdef";

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_slug_of_22_fills_40_whole_and_one_of_23_is_cut_hashed_and_still_40() {
        let s = validate_slug("abcdefghijklmnopqrstuv", HEAD);
        assert_eq!(s, "validate-abcdefghijklmnopqrstuv-01234567");
        assert_eq!(s.len(), 40);
        let s = validate_slug("abcdefghijklmnopqrstuvw", HEAD);
        assert_eq!(s.len(), 40);
        assert_eq!(s, "validate-abcdefghijklmno-630e3a-01234567");
    }

    #[test]
    fn a_cut_on_a_dash_leaves_no_double_dash_and_no_head_gives_the_prefix() {
        let s = validate_slug("abcdefghijklmn-pqrstuvwxyz", HEAD);
        assert_eq!(s, "validate-abcdefghijklmn-14ca22-01234567");
        let pre = validate_slug("red-arc-org-light-no-data-the-home-healt", "");
        assert_eq!(
            validate_slug("red-arc-org-light-no-data-the-home-healt", HEAD),
            format!("{pre}01234567")
        );
        assert_eq!(validate_slug("crit", ""), "validate-crit-");
    }

    #[test]
    fn a_review_needs_the_workflow_scope_when_its_author_did() {
        let of = |t: &str| tags(&fleet_base::json::parse(&format!(r#"{{"tags":"{t}"}}"#)).unwrap());
        assert_eq!(
            of("tier3 needs:workflow-scope"),
            "validate needs:workflow-scope"
        );
        assert_eq!(of("tier3 needs:cluster"), "validate");
    }

    #[test]
    fn a_fail_or_no_ruling_is_asked_again_and_a_pass_is_not() {
        assert!(asks_again("fail"));
        assert!(asks_again(""));
        assert!(!asks_again("pass"));
    }

    #[test]
    fn the_hash_is_sha1sum_of_the_here_string() {
        // printf 'abc\n' | sha1sum
        assert_eq!(hash6("abc"), "03cfd7");
    }

    #[test]
    fn parse_refuses_as_the_bash_did() {
        let p = |a: &[&str]| parse(&args(a)).err().unwrap_or_default();
        assert_eq!(p(&[]), "validate: needs a slug");
        assert_eq!(p(&["s", "--nope"]), "validate: unknown argument: --nope");
        assert_eq!(p(&["s", "--pr"]), "validate: --pr needs a value");
        let need = "validate: needs --pr <owner>/<repo>#<N>, --head <sha> and --why <text>";
        assert_eq!(
            p(&["s", "--pr", "o/r#1", "--head", "XYZ12345", "--why", "w"]),
            need
        );
        assert_eq!(
            p(&["s", "--pr", "o/r/x#1", "--head", HEAD, "--why", "w"]),
            need
        );
        assert_eq!(
            p(&["s", "--pr", "o/r#1", "--head", HEAD, "--why", ""]),
            need
        );
        let a = parse(&args(&[
            "s",
            "--pr",
            "o/r#1",
            "--partial",
            "--head",
            HEAD,
            "--why",
            "w",
            "--forgejo",
            "h/o/r",
        ]))
        .unwrap();
        assert!(a.partial);
        assert_eq!((a.pr.as_str(), a.fj.as_str()), ("o/r#1", "h/o/r"));
    }

    #[test]
    fn plan_land_args_names_one_open_phase_and_quotes_its_name() {
        let d = Scratch::new("plan-land-args");
        let plan = d.0.join("p.md");
        write(
            &plan,
            "# P\n\n## Phases\n- [x] one done\n- [ ] it's two\n- [ ] three\n",
        );
        let it = |ph: &str| {
            fleet_base::json::parse(&format!(r#"{{"plan":"{}","phases":{ph}}}"#, plan.display()))
                .unwrap()
        };
        assert_eq!(
            plan_land_args(&it("\"2\"")),
            format!(" --plan {} --phase 'it'\\''s two'", plan.display())
        );
        assert_eq!(plan_land_args(&it("\"1\"")), "");
        assert_eq!(plan_land_args(&it("\"2,3\"")), "");
        assert_eq!(plan_land_args(&Value::Null), "");
    }

    #[test]
    fn the_brief_reads_a_forgejo_pr_without_gh_and_a_partial_has_no_plan() {
        let a = Ask {
            slug: "ar-1".into(),
            pr: "o/r#5".into(),
            head: HEAD.into(),
            why: "critical".into(),
            fj: "git.example/o/r".into(),
            partial: true,
        };
        let b = brief(&a, "validate-ar-1-01234567", " --plan p --phase 'x'");
        assert!(b.contains("This PR is on Forgejo (git.example/o/r)"), "{b}");
        assert!(
            b.contains("https://git.example/api/v1/repos/o/r/pulls/5"),
            "{b}"
        );
        assert!(!b.contains("gh pr"), "{b}");
        for part in [
            "git fetch <remote> pull/5/head && git checkout --detach FETCH_HEAD",
            // the token reaches curl on its stdin, never its argv, where ps shows it
            "| curl -s -K - https://git.example/",
            "base: .base.ref",
        ] {
            assert!(b.contains(part), "no {part} in {b}");
        }
        assert!(!b.contains("curl -s -H"), "{b}");
        assert!(
            b.contains("`agent-land 5 --repo o/r --item ar-1 --partial --verdict"),
            "{b}"
        );
        assert!(b.ends_with("then wind down.\n"));
        assert!(b.contains("Judge the design too"), "{b}");
        let a = Ask {
            fj: String::new(),
            partial: false,
            ..a
        };
        let b = brief(&a, "validate-ar-1-01234567", " --plan p --phase 'x'");
        assert!(b.contains("`gh pr checkout 5 -R o/r --detach`"), "{b}");
        // NEGATIVE CONTROL: a GitHub PR's brief names no other forge
        assert!(!b.contains("Forgejo") && !b.contains("--partial"), "{b}");
        assert!(b.contains("Judge the design too"), "{b}");
        assert!(
            b.contains("--item ar-1 --plan p --phase 'x' --verdict"),
            "{b}"
        );
        assert!(b.contains("Add `--body-only` to a fail"), "{b}");
    }
}
