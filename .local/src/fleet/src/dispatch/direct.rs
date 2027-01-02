//! `fleet-dispatch direct-land <slug> [--rc <n>]`: the tail of every sandboxed run (gateway.rs),
//! outside its sandbox, in its worktree, given the run's exit status. The diff a run that ended
//! clean left is committed on the worktree's branch, pushed, opened as a PR and landed by agent-land
//! once checks that ran are green (--ran-checks): with no review for a pair model-lane promoted for
//! the class (the item's `direct:`), after a second agent's review for one it has not (its
//! `trainee:`, the land rules' `unproven`); agent-land records the PR on the item and closes its row. A run that exited non-zero, no diff, a diff on GUARDED paths, a protected file or
//! one the deployed pre-commit refuses (git itself runs no hook: `NO_HOOKS`), or a
//! commit, push, PR or landing that fails closes the PR and sends the row back (`back`); a PR that
//! merged before agent-land failed stays.

use super::sys::{self, TOOL};
use crate::ask::sys::{run, Opt};
use fleet_base::call::say;
use fleet_base::ere::Ere;
use fleet_base::json::Value;
use std::path::{Path, PathBuf};

/// Paths a direct run's diff may not touch, as an ERE on the repo-relative path. Its commit runs
/// the repo's hooks outside the sandbox and lands on its CI, so a diff that edits either would run
/// or grade itself; core.hooksPath is added to these.
const GUARDED: &str = r"^(\.github|\.forgejo|\.githooks|\.husky)/";
/// The protected files' list, from this checkout's `.local`.
const PROTECTED: &str = "../.config/agent-ask/protected-files.md";
const SHOWN_BAD: usize = 3; // mechanism: the paths a refusal names, enough to find the rest
const LAND_WAITS: i32 = 5; // mechanism: agent-land's exit when the PR waits on a second agent's review
const LAND_LEFT: i32 = 6; // mechanism: agent-land's exit when it left the item to dispatch, its PR in a merge queue

/// git, what it prints shown in the pane as the bash's was.
pub(super) fn git(words: &[&str]) -> i32 {
    let mut w = vec!["git"];
    w.extend_from_slice(words);
    sys::shown(&w)
}

pub(super) fn git_out(words: &[&str]) -> Option<String> {
    let mut w = vec!["git"];
    w.extend_from_slice(words);
    let r = sys::read(&w, None);
    r.ok().then_some(r.out)
}

/// linked_base: HEAD of the linked worktree this runs in, None in a main checkout or outside a
/// repo, where `back`'s reset would discard work. In a main checkout --git-dir and
/// --git-common-dir are the same path.
pub(super) fn linked_base() -> Option<String> {
    let head = git_out(&["rev-parse", "HEAD"])?;
    let dirs = git_out(&[
        "rev-parse",
        "--path-format=absolute",
        "--git-dir",
        "--git-common-dir",
    ])?;
    let mut l = dirs.lines();
    let (gitdir, common) = (l.next().unwrap_or(""), l.next().unwrap_or(""));
    (!gitdir.is_empty() && !common.is_empty() && gitdir != common).then_some(head)
}

/// The kind of no-diff the run declared in `file`'s first line, the file then removed so it never
/// counts as the run's diff; empty with no file.
pub(super) fn take_no_diff(file: &Path) -> &'static str {
    if !file.is_file() {
        return "";
    }
    let text = std::fs::read(file).unwrap_or_default();
    let _ = std::fs::remove_file(file);
    super::trainee::no_diff_kind(text.split(|b| *b == b'\n').next().unwrap_or_default())
}

/// Put the worktree back at its base, saying so, as `verb`, when it cannot.
pub(super) fn restore(verb: &str, base: &str) {
    if git(&["reset", "-q", "--hard", base]) == 0 && git(&["clean", "-fdq"]) == 0 {
        return;
    }
    let here = std::env::current_dir().unwrap_or_default();
    say(
        TOOL,
        &format!(
            "{verb}: could not put {} back at {base}, so wt reap leaves it",
            here.display()
        ),
    );
}

/// The board's trailing tags (#size/s #high) are no part of a commit or PR title.
fn title_of(headline: &str) -> String {
    let mut s = headline;
    let mut cut = false;
    loop {
        let t = s.trim_end();
        let Some(i) = t.rfind(char::is_whitespace) else {
            break;
        };
        let tail = &t[i..].trim_start();
        if !(tail.starts_with('#') && tail.len() > 1) {
            break;
        }
        s = &t[..i];
        cut = true;
    }
    if cut { s.trim_end() } else { headline }.to_string()
}

/// The row key of item_board_row: the part of `.row` after its project, nothing with no row.
fn row_key(it: &Value) -> String {
    let row = it.at("row").as_str().unwrap_or("");
    row.split_once(':').map_or("", |(_, k)| k).to_string()
}

/// Why a direct run may not land the staged paths `names` (git's `-z` list), None when it may. `list`
/// names the protected files, which wait on the human's yes: a direct run has no session to wait in.
fn refused(names: &str, hooks: Option<&str>, list: &str) -> Option<String> {
    let bad = guarded(names, hooks).join(",");
    if !bad.is_empty() {
        return Some(format!(
            "its diff touches hook or CI paths ({bad}), which a direct run may not"
        ));
    }
    let Some(held) = crate::ask::consent::protected(list, names) else {
        return Some(format!("{list} cannot be read or names no file"));
    };
    let held = held.into_iter().take(SHOWN_BAD).collect::<Vec<_>>();
    (!held.is_empty()).then(|| {
        format!(
            "its diff changes a protected file ({}), which waits on the human's yes",
            held.join(",")
        )
    })
}

/// Git with no hook: a hook the run's tree reaches (a pre-push that runs its lint, the global dispatcher that runs its
/// committed .githooks) would run the run's own code outside the sandbox, before any review.
const NO_HOOKS: &[&str] = &["-c", "core.hooksPath=/dev/null"];

/// Why the staged diff may not be committed: hook or CI paths, a protected file, or the deployed pre-commit's refusal.
fn staged_refusal() -> Option<String> {
    let names = git_out(&[&crate::ask::consent::NAMES[..], &["--cached"]].concat());
    let hooks = git_out(&["config", "--local", "core.hooksPath"]);
    let list = fleet_base::checkout::local()
        .map_or(String::new(), |l| l.join(PROTECTED).display().to_string());
    if let Some(why) = refused(&names.unwrap_or_default(), hooks.as_deref(), &list) {
        return Some(why);
    }
    // After the guard, so the scan reads its token list as the base has it.
    let hp = hooks
        .as_deref()
        .map(str::trim_end)
        .filter(|h| !h.is_empty())?;
    let read = |w: &[&str]| git_out(w).unwrap_or_default().trim_end().to_string();
    let common = read(&["rev-parse", "--path-format=absolute", "--git-common-dir"]);
    let top = read(&["rev-parse", "--show-toplevel"]);
    let hook = match deployed_pre_commit(hp, Path::new(&common), Path::new(&top)) {
        Ok(h) if h.is_file() => h,
        Ok(h) => {
            return Some(format!(
                "its hooks path names no pre-commit ({})",
                h.display()
            ))
        }
        Err(why) => return Some(why),
    };
    let shown = hook.display().to_string();
    (sys::shown(&[&shown]) != 0)
        .then(|| format!("the repo's pre-commit ({shown}) refused its diff or could not run"))
}

/// The repo's pre-commit as the deployed main checkout has it (the parent of the common git dir, which the run never
/// writes): a relative core.hooksPath resolves there, never in the run's tree (dotfiles' leak scan on the workers).
/// A path that still lands in the run's tree, or a checkout that could not be read, is refused.
fn deployed_pre_commit(hooks: &str, common: &Path, top: &Path) -> Result<PathBuf, String> {
    let main = common
        .parent()
        .filter(|m| !m.as_os_str().is_empty() && !top.as_os_str().is_empty())
        .ok_or_else(|| {
            format!("its main checkout could not be read, so its pre-commit ({hooks}) cannot run")
        })?;
    let dir = main.join(hooks);
    if dir.starts_with(top) {
        return Err(format!(
            "its hooks path ({}) is in the run's own tree",
            dir.display()
        ));
    }
    Ok(dir.join("pre-commit"))
}

/// The paths of the staged diff that GUARDED (or the repo's hooks path) names, the first few.
fn guarded(names: &str, hooks: Option<&str>) -> Vec<String> {
    let pat = match hooks {
        Some(hp) => format!("{GUARDED}|^{}/", hp.trim_end_matches('/')),
        None => GUARDED.to_string(),
    };
    let re = Ere::new(&pat);
    names
        .split('\0')
        .filter(|n| re.is_match(n))
        .take(SHOWN_BAD)
        .map(String::from)
        .collect()
}

struct Run<'a> {
    slug: &'a str,
    /// The run's `harness:model`.
    drc: String,
    /// model-lane has not promoted the pair for the item's class, so its PR waits on a review.
    unproven: bool,
    base: String,
}

impl Run<'_> {
    /// direct_back: the row back on claude, the note saying why (agent-queue move reads the running
    /// -> queued step as a redo on the run, which model-lane counts), and the worktree back at its
    /// base so wt reaps it; its `direct:` or `trainee:` stays, so no ladder run takes it again (row_why), and
    /// its review_fix goes, as a trainee reject's does.
    fn back(&self, why: &str) -> i32 {
        let note = format!("note=direct run {} did not land: {why}", self.drc);
        let sent = sys::queue_quiet(sys::queue(&[
            "set",
            self.slug,
            "agent=claude",
            "model=",
            "routed=",
            "review_fix=",
            &note,
        ])) == 0
            && sys::queue_quiet(sys::queue(&[
                "move", self.slug, "queued", "--cause", "reject",
            ])) == 0;
        if !sent {
            say(
                TOOL,
                &format!(
                    "direct-land: could not send {} back to the queue ({why})",
                    self.slug
                ),
            );
            return 1;
        }
        restore("direct-land", &self.base);
        say(
            TOOL,
            &format!(
                "direct-land: {} is back in the queue, on claude: {why}",
                self.slug
            ),
        );
        0
    }
}

pub fn direct_land_verb(args: &[String]) -> i32 {
    let Some(slug) = args.first().filter(|s| !s.is_empty()) else {
        say(TOOL, "direct-land: needs a slug");
        return 2;
    };
    let rc = rc_arg(args);
    let Some(it) = sys::show(slug) else {
        say(TOOL, &format!("direct-land: no queue item {slug}"));
        return 1;
    };
    let (drc, unproven) = sandboxed_pair(&it);
    if drc.is_empty() {
        say(TOOL, &format!("direct-land: no sandboxed run took {slug}"));
        return 2;
    }
    let state = super::shell_text(it.at("state"));
    if state != "running" {
        say(
            TOOL,
            &format!("direct-land: {slug} is {state}, not running"),
        );
        return 2;
    }
    let here = std::env::current_dir()
        .unwrap_or_default()
        .display()
        .to_string();
    let Some(base) = linked_base() else {
        say(TOOL, &format!("direct-land: {here} is no linked worktree"));
        return 1;
    };
    let r = Run {
        slug,
        drc,
        unproven,
        base,
    };
    // Read and removed before anything is staged, so it never counts as the run's diff.
    let nodiff = take_no_diff(Path::new(".no-diff"));
    // An unproven run's diff is read whichever way it ended; with none, the trainee reject reads its end.
    if rc != "0" && !unproven {
        return r.back(&format!(
            "the run exited {rc} (a timeout, crash or provider error)"
        ));
    }
    match r.open_pr(&it, nodiff) {
        Ok(pr) => r.land(&pr, &here),
        Err(code) => code,
    }
}

/// The run's exit, from `--rc <n>`: 0 with none given, 1 for an empty one.
fn rc_arg(args: &[String]) -> &str {
    match args.get(1).map(String::as_str) {
        Some("--rc") => args
            .get(2)
            .filter(|s| !s.is_empty())
            .map_or("1", String::as_str),
        _ => "0",
    }
}

/// The pair that ran the item and whether it is unproven: its `direct:`, else its `trainee:`.
fn sandboxed_pair(it: &Value) -> (String, bool) {
    match super::key_text(it, "direct") {
        d if !d.is_empty() => (d, false),
        _ => (super::key_text(it, "trainee"), true),
    }
}

impl Run<'_> {
    /// An unproven run that left no diff, however it ended: the trainee reject, which files the
    /// run's outcome by what its .no-diff declared or what ended its session (a provider end holds
    /// the source), and sends the row back on claude; then the worktree back at its base.
    fn reject_empty(&self, it: &Value, nodiff: &str) -> i32 {
        self.rejected(super::trainee_verbs::reject_empty(self.slug, it, nodiff))
    }

    /// An unproven run whose diff touches a file its sandbox could not build (no cargo or npm
    /// build; the brief says so before the run): the trainee reject, then the worktree back at
    /// its base. None for a diff it could build.
    fn reject_unbuildable(&self) -> Option<i32> {
        let top = git_out(&["rev-parse", "--show-toplevel"]).unwrap_or_default();
        let file = super::trainee_verbs::unbuildable(top.trim_end(), &self.base)?;
        Some(self.rejected(super::trainee_verbs::reject_unbuildable(self.slug, &file)))
    }

    /// A trainee reject's exit; once the row is back in the queue the worktree goes back to its base.
    fn rejected(&self, rc: i32) -> i32 {
        if rc == 0 {
            restore("direct-land", &self.base);
        }
        rc
    }

    /// The run's diff committed, pushed and opened as a PR: its number, or the exit of sending it back.
    fn open_pr(&self, it: &Value, nodiff: &str) -> Result<String, i32> {
        let Some(branch) = git_out(&["symbolic-ref", "--short", "-q", "HEAD"]) else {
            return Err(self.back("its worktree is on no branch"));
        };
        if git(&["add", "-A"]) != 0 {
            return Err(self.back("its diff could not be staged"));
        }
        if git(&["diff", "--cached", "--quiet"]) == 0 {
            if self.unproven {
                return Err(self.reject_empty(it, nodiff));
            }
            let said = if nodiff.is_empty() {
                String::new()
            } else {
                format!(" (its .no-diff says {nodiff})")
            };
            return Err(self.back(&format!("it left no diff{said}")));
        }
        if let Some(why) = staged_refusal() {
            return Err(self.back(&why));
        }
        if self.unproven {
            if let Some(rc) = self.reject_unbuildable() {
                return Err(rc);
            }
        }
        let title = title_of(&crate::queue::store::headline(it));
        let trailer = format!("Direct: {}", self.drc);
        if git(&[NO_HOOKS, &["commit", "-q", "-m", &title, "-m", &trailer]].concat()) != 0 {
            return Err(self.back("the commit failed"));
        }
        if git(&[NO_HOOKS, &["push", "-q", "-u", "origin", &branch]].concat()) != 0 {
            return Err(self.back(&format!("the push of {branch} failed")));
        }
        let body = super::ladder::direct_pr_body(it, &self.drc, &row_key(it), self.unproven);
        let words = [
            "gh", "pr", "create", "--head", &branch, "--title", &title, "--body", &body,
        ];
        // its stderr shown, so a failed create says why in the pane
        let made = run(&words, &Opt::default());
        if made.code != 0 {
            git(&["push", "-q", "origin", "--delete", &branch]);
            return Err(self.back("gh pr create failed"));
        }
        Ok(made
            .out
            .trim_end()
            .rsplit('/')
            .next()
            .unwrap_or("")
            .to_string())
    }

    /// agent-land on the PR: landed, parked in review, merged with a failed record, or closed and sent back.
    fn land(&self, pr: &str, here: &str) -> i32 {
        let slug = self.slug;
        let lrc = crate::land::landing::land(pr, slug);
        if lrc == 0 {
            let (drc, how) = (
                &self.drc,
                if self.unproven { "" } else { " with no review" },
            );
            say(
                TOOL,
                &format!("direct-land: {slug} landed as #{pr}, by {drc}{how}"),
            );
            return 0;
        }
        // The PR waits on its validate item (an unproven pair, critical, gate-change or a sampled tier-3 item), whose session lands it.
        if lrc == LAND_WAITS {
            if sys::queue_quiet(sys::queue(&["move", slug, "review"])) != 0 {
                say(
                    TOOL,
                    &format!("direct-land: could not park {slug} in review; it stays running"),
                );
            }
            say(
                TOOL,
                &format!(
                    "direct-land: #{pr} waits on a second agent's review; {slug} is in review"
                ),
            );
            return 0;
        }
        // The item is where agent-land put it, and the PR is good: closing it would throw the run's work away.
        if lrc == LAND_LEFT {
            say(TOOL, &format!("direct-land: #{pr} is in its merge queue or behind a hold; agent-land left {slug} to dispatch"));
            return 0;
        }
        // agent-land can fail after its merge (the record, the row); the work is in, so nothing is redone.
        if merged(pr, here) {
            say(TOOL, &format!("direct-land: #{pr} merged, but agent-land failed after it; {slug} stays running: agent-land {pr} --item {slug} records it"));
            return 1;
        }
        let why = format!(
            "agent-land refused or failed this direct run of {}; the row goes back to the queue, on claude.",
            self.drc
        );
        if sys::quiet(&[
            "gh",
            "pr",
            "close",
            pr,
            "--delete-branch",
            "--comment",
            &why,
        ]) != 0
        {
            say(TOOL, &format!("direct-land: could not close #{pr}"));
        }
        self.back(&format!("agent-land #{pr} failed"))
    }
}

/// The PR's state as `agent-core forge view` reads it, MERGED or not.
fn merged(pr: &str, here: &str) -> bool {
    sys::forge_pr(&["view", pr, here, "state", ".state"], false)
        .out
        .trim()
        == "MERGED"
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::calls::Script;

    #[test]
    fn the_pre_commit_is_the_deployed_checkouts_never_the_runs() {
        let (common, top) = (Path::new("/home/u/.dotfiles/.git"), Path::new("/w/wt"));
        let hook = |h| deployed_pre_commit(h, common, top);
        assert_eq!(
            hook("/home/u/.dotfiles/.githooks"),
            Ok(PathBuf::from("/home/u/.dotfiles/.githooks/pre-commit"))
        );
        // A relative path (the workers' clones) resolves against the main checkout, never the run's tree.
        assert_eq!(
            hook(".githooks"),
            Ok(PathBuf::from("/home/u/.dotfiles/.githooks/pre-commit"))
        );
        // NEGATIVE CONTROL: a path in the run's tree, or no checkout read, is refused
        assert!(hook("/w/wt/.githooks")
            .unwrap_err()
            .contains("in the run's own tree"));
        assert!(deployed_pre_commit(".githooks", Path::new(""), top)
            .unwrap_err()
            .contains("could not be read"));
        assert!(deployed_pre_commit(".githooks", common, Path::new("")).is_err());
    }

    #[test]
    fn a_title_drops_the_boards_trailing_tags() {
        assert_eq!(title_of("fix(x): a thing #size/s #high"), "fix(x): a thing");
        assert_eq!(title_of("fix(x): a  thing #size/s  "), "fix(x): a  thing");
        // NEGATIVE CONTROL: a tag inside the title stays, and so does a title of tags alone
        assert_eq!(title_of("fix: #42 is wrong"), "fix: #42 is wrong");
        assert_eq!(title_of("#size/s"), "#size/s");
    }

    #[test]
    fn the_guard_names_ci_and_hook_paths_and_the_repos_hooks_path() {
        let names = ".github/workflows/ci.yml\0src/a.rs\0.githooks/pre-commit\0hooks/x\0.husky/a\0.forgejo/b\0";
        assert_eq!(
            guarded(names, None),
            [
                ".github/workflows/ci.yml",
                ".githooks/pre-commit",
                ".husky/a"
            ]
        );
        assert_eq!(guarded("hooks/x\0src/a", Some("hooks/")), ["hooks/x"]);
        // NEGATIVE CONTROL: a path that only contains a guarded name is no hit
        assert!(guarded("src/.github/x\0docs/.husky", None).is_empty());
    }

    #[test]
    fn the_row_key_is_the_part_after_the_project() {
        let it = fleet_base::json::parse(r#"{"row":"agent-runtime:ar-1:x"}"#).unwrap();
        assert_eq!(row_key(&it), "ar-1:x");
        // NEGATIVE CONTROL: no row, no key
        assert_eq!(row_key(&fleet_base::json::parse("{}").unwrap()), "");
    }

    #[test]
    fn a_direct_run_that_cannot_go_back_to_the_queue_keeps_its_worktree() {
        let run = Run {
            slug: "s",
            drc: "codex:m".into(),
            unproven: false,
            base: "abc".into(),
        };
        // Neither refusal resets the tree: its diff is the only copy of the run's work.
        for (set, moved) in [(1, 0), (0, 1)] {
            let s = Script::new();
            s.on("agent-queue set", set, "", "")
                .on("agent-queue move", moved, "", "");
            assert_eq!(run.back("red"), 1);
            assert_eq!(s.count("git"), 0, "{:?}", s.log());
        }
        let s = Script::new();
        s.ok("agent-queue", "").ok("git", "");
        assert_eq!(run.back("red"), 0);
        assert_eq!(s.count("note=direct run codex:m did not land: red"), 1);
        assert_eq!(s.count("agent-queue move s queued --cause reject"), 1);
        assert_eq!(s.count("reset -q --hard abc"), 1, "{:?}", s.log());
    }
}
