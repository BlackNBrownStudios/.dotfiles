//! Stage prompt rendering and the landing arguments a review inherits.

use super::Ask;
use crate::dispatch::sys::split_ref;
use crate::dispatch::{key_text, shell_text};
use fleet_base::json::Value;

/// ` --plan <file> --phase '<line>'` when the item holds one open phase of a plan, else nothing.
pub fn plan_land_args(it: &Value) -> String {
    let (plan, ph) = (key_text(it, "plan"), key_text(it, "phases"));
    if plan.is_empty() || ph.is_empty() || !fleet_store::queue::plan::is_label(&ph) {
        return String::new();
    }
    let open: Vec<Value> = fleet_store::plans::phase_list(&plan)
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

/// The prompt named by the target stage; all worker prompts are rendered here.
pub fn worker(
    a: &Ask,
    slug: &str,
    root: &Value,
    def: &agent_core::factory::Factory,
    target: &str,
) -> Result<String, String> {
    let stage = def
        .stages
        .get(target)
        .ok_or_else(|| format!("unknown stage {target}"))?;
    match stage.prompt.as_deref() {
        Some("review") => Ok(brief(a, slug, &plan_land_args(root))),
        Some("plan" | "item") => {
            let source = key_text(root, "task");
            let stage_q = fleet_base::quoted(target);
            let root_q = fleet_base::quoted(&a.slug);
            Ok(format!("Factory stage {target}, queue item {slug}, for {}.\n\n{source}\n\nWork on PR {} at {}. Complete only stage {target}. Its outputs are {}. Do not land or close the parent item. When finished, run `fleet-dispatch stage-finish {root_q} {stage_q} <output> --pr {} --head {} --why <result>`. The completion command closes {slug} after recording its output.\n", a.slug, a.pr, a.head, stage.outputs.join(", "), fleet_base::quoted(&a.pr), fleet_base::quoted(&a.head)))
        }
        prompt => Err(format!(
            "stage {target} has no runnable prompt ({prompt:?})"
        )),
    }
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
            stage: String::new(),
            facts: String::new(),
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
