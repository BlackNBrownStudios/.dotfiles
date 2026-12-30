//! `agent-core wt <verb>`: `wt`'s repo plumbing for its bash ([`crate::wt`]). A yes-or-no verb answers
//! by its exit code alone (0 yes, 1 no); a verb that names something prints it, one a line.
//!
//! - `ready`: exit 0, so `wt` can tell this group is in the agent-core it runs (a build behind its bash
//!   would answer every yes-or-no verb no, and an editor or process check read no as nothing inside)
//! - `trunk-remote <repo>`: the remote the repo lands on
//! - `default-branch <repo>`, `base-ref <repo> <branch>`: the trunk's name and the ref to cut from (1: none)
//! - `branch-name <repo> <n> [<stamp>]`: a fresh `agent-<n>-<stamp>` branch name (stamp: now, UTC)
//! - `is-husk <path>`, `submodule-unfilled <dir>`, `submodule-pushed <dir> [<rev>]`, `editor-open <path>`
//! - `dirty-count <path>`: the count of uncommitted work; 1 and git's first error line when status fails
//! - `srt-masks`, `srt-unmask <path>`: srt's mask names; delete a tree's untracked placeholders
//! - `landed <path> <base>`, `in-merged-pr <dir> <branch> <rev>`, `merged-pr-heads <dir> <branch>`
//! - `scan-warm <file> [<main>...]`: read the PR store once into the scan file `WT_SCAN_FILE` names
//! - `submodule-list <path>` (`<name> TAB <path>`), `empty-submodules <path>`,
//!   `submodule-worktrees <path>` (the first; 1: none), `heal-submodule-urls <path>`
//! - `pids-inside <path> [exe]`: pids whose cwd (or executable) is the path or below

use super::{print_lines, usage};
use crate::wt::merged::{self, Scan};
use crate::wt::repo::{self, Masks};

fn yes(b: bool) -> i32 {
    i32::from(!b)
}

fn one(v: Option<String>) -> i32 {
    match v {
        Some(s) => print_lines([s]),
        None => 1,
    }
}

pub fn run(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a.as_slice() {
        ["trunk-remote", r] => print_lines([repo::trunk_remote(r)]),
        ["default-branch", r] => one(repo::default_branch(r)),
        ["base-ref", r, b] => one(repo::base_ref(r, b)),
        ["branch-name", r, n] => print_lines([repo::branch_name(r, n, &repo::stamp_now())]),
        ["branch-name", r, n, stamp] => print_lines([repo::branch_name(r, n, stamp)]),
        ["is-husk", p] => yes(repo::is_husk(p)),
        ["dirty-count", p] => match repo::dirty_count(p, &Masks::default()) {
            Ok(n) => print_lines([n.to_string()]),
            Err(e) => {
                print_lines([e]);
                1
            }
        },
        ["srt-masks"] => print_lines(Masks::default().get().to_vec()),
        ["srt-unmask", p] => {
            repo::srt_unmask(p, &Masks::default());
            0
        }
        ["submodule-pushed", d] => yes(repo::submodule_pushed(d, "HEAD")),
        ["submodule-pushed", d, rev] => yes(repo::submodule_pushed(d, rev)),
        ["submodule-unfilled", d] => yes(repo::submodule_unfilled(d)),
        ["submodule-list", p] => print_lines(repo::submodule_list(p).into_iter().map(|(n, s)| format!("{n}\t{s}"))),
        ["empty-submodules", p] => print_lines(repo::empty_submodules(p)),
        ["submodule-worktrees", p] => one(repo::submodule_worktrees(p)),
        ["heal-submodule-urls", p] => {
            repo::heal_submodule_urls(p);
            0
        }
        ["editor-open", p] => yes(repo::editor_open(p)),
        ["pids-inside", p] => print_lines(repo::pids_inside(p, "cwd")),
        ["pids-inside", p, "exe"] => print_lines(repo::pids_inside(p, "exe")),
        ["ready"] => 0,
        ["landed", p, base] => yes(merged::landed(p, base, &Scan::from_env())),
        ["in-merged-pr", d, b, rev] => yes(merged::in_merged_pr(d, b, rev, &Scan::from_env())),
        ["merged-pr-heads", d, b] => print_lines(merged::merged_pr_heads(d, b, &Scan::from_env())),
        ["scan-warm", file, mains @ ..] => {
            let mains: Vec<String> = mains.iter().map(|m| m.to_string()).collect();
            match merged::warm(file, &mains) {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("agent-core wt scan-warm: {file}: {e}");
                    1
                }
            }
        }
        _ => usage(
            "wt: trunk-remote, default-branch, base-ref, branch-name, is-husk, dirty-count, srt-masks, srt-unmask, \
             submodule-pushed, submodule-unfilled, submodule-list, empty-submodules, submodule-worktrees, \
             heal-submodule-urls, editor-open, pids-inside, landed, in-merged-pr, merged-pr-heads or scan-warm, \
             with their arguments",
        ),
    }
}
