//! `agent-core wt <verb>`: `wt`'s repo plumbing for the bash and bats that reach it ([`crate::wt`]). A yes-or-no verb answers
//! by its exit code alone (0 yes, 1 no); a verb that names something prints it, one a line.
//!
//! - `trunk-remote <repo>`: the remote the repo lands on; `default-branch <repo>`: the trunk's name (1: none)
//! - `branch-name <repo> <n> [<stamp>]`: a fresh `agent-<n>-<stamp>` branch name (stamp: now, UTC)
//! - `submodule-pushed <dir> [<rev>]`
//! - `dirty-count <path>`: the count of uncommitted work; 1 and git's first error line when status fails
//! - `srt-masks`: srt's mask names
//! - `landed <path> <base>`, `in-merged-pr <dir> <branch> <rev>`, `merged-pr-heads <dir> <branch>`
//! - `scan-warm <file> [<main>...]`: write what one scan reads of the PR store to a file, to time or look at
//! - `submodule-list <path>` (`<name> TAB <path>`), `submodule-worktrees <path>` (the first; 1: none),
//!   `heal-submodule-urls <path>`
//! - `pids-inside <path> [exe]`: pids whose cwd (or executable) is the path or below
//! - `live-sessions`: tmux on every server; wt's own calls go to `WT_SERVER`, else `$TMUX`'s
//! - `work-reason <path>` (0 safe, 1 held, 2 no worktree), `occupied-reason <path>`, `reap-reason <path>`
//!   (1 with the reason), `idle-prompt <path>` (`<server> <pid>...`)
//! - `state <path>` (`<state> TAB <reason>`), `gc-states`: the gc state words
//! - `worktrees-of <main>` (`<path> TAB <branch>`): the picker's trees
//! - `slot-candidates <repo> <main>`, `next-slot <repo> <main> [-- <candidate>...]` (`N TAB fresh|recycle`)
//! - `recycle <path> <n> <base>`, `run <file>`
//! - `prepare <main> <path> <n> <recycle|fresh> [<commit>]`: `wt new`'s slow half, the fetch and the cut;
//!   `hold <path>`. `wt` itself (`new`, `list`, `orphans` and the rest) is the `wt` binary ([`crate::wt::cli`])

use super::usage;
use crate::print_lines;
use crate::wt::merged::{self, Scan};
use crate::wt::repo::{self, Masks};
use crate::wt::run::Run;
use crate::wt::state::{self, Work};
use crate::wt::{new, pane, recycle, rows, slots};

fn yes(b: bool) -> i32 {
    i32::from(!b)
}

/// A reason when there is one, exit 1 with it; exit 0 when there is none.
fn reason(v: Option<String>) -> i32 {
    v.map_or(0, |r| {
        print_lines([r]);
        1
    })
}

fn one(v: Option<String>) -> i32 {
    match v {
        Some(s) => print_lines([s]),
        None => 1,
    }
}

const USAGE: &str =
    "wt: trunk-remote, default-branch, branch-name, dirty-count, srt-masks, submodule-pushed, \
     submodule-list, submodule-worktrees, heal-submodule-urls, pids-inside, landed, in-merged-pr, \
     merged-pr-heads, scan-warm, live-sessions, work-reason, occupied-reason, reap-reason, idle-prompt, \
     state, gc-states, worktrees-of, slot-candidates, next-slot, recycle, run, prepare or hold, with their \
     arguments";

pub fn run(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let run = Run::verb();
    match a.as_slice() {
        ["trunk-remote", r] => print_lines([repo::trunk_remote(r)]),
        ["default-branch", r] => one(repo::default_branch(r)),
        ["branch-name", r, n] => print_lines([repo::branch_name(r, n, &repo::stamp_now())]),
        ["branch-name", r, n, stamp] => print_lines([repo::branch_name(r, n, stamp)]),
        ["dirty-count", p] => match repo::dirty_count(p, &Masks::default()) {
            Ok(n) => print_lines([n.to_string()]),
            Err(e) => {
                print_lines([e]);
                1
            }
        },
        ["srt-masks"] => print_lines(Masks::default().get().to_vec()),
        ["submodule-pushed", d] => yes(repo::submodule_pushed(d, "HEAD")),
        ["submodule-pushed", d, rev] => yes(repo::submodule_pushed(d, rev)),
        ["submodule-list", p] => print_lines(
            repo::submodule_list(p)
                .into_iter()
                .map(|(n, s)| format!("{n}\t{s}")),
        ),
        ["submodule-worktrees", p] => one(repo::submodule_worktrees(p)),
        ["heal-submodule-urls", p] => {
            repo::heal_submodule_urls(p);
            0
        }
        ["pids-inside", p] => print_lines(repo::pids_inside(p, "cwd")),
        ["pids-inside", p, "exe"] => print_lines(repo::pids_inside(p, "exe")),
        ["landed", p, base] => yes(merged::landed(&run, p, base)),
        ["in-merged-pr", d, b, rev] => yes(merged::in_merged_pr(d, b, rev, &run.scan)),
        ["merged-pr-heads", d, b] => print_lines(merged::merged_pr_heads(d, b, &run.scan)),
        ["scan-warm", file, mains @ ..] => scan_warm(file, mains),
        _ => new_verb(&run, &a)
            .or_else(|| state_verb(&run, &a))
            .or_else(|| rows_verb(&run, &a))
            .unwrap_or_else(|| usage(USAGE)),
    }
}

/// What one scan of `mains` reads of the PR store, written to `file`; no file when the store gave nothing.
fn scan_warm(file: &str, mains: &[&str]) -> i32 {
    let mains: Vec<String> = mains.iter().map(|m| m.to_string()).collect();
    let scan = Scan::read(&mains);
    if !scan.read {
        return 0;
    }
    match std::fs::write(file, scan.lines().join("\n") + "\n") {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("agent-core wt scan-warm: {file}: {e}");
            1
        }
    }
}

/// The `wt/new.rs` verbs (P7d): `wt new` and the halves of it a pane, reap and archive call. None for
/// any other verb, which `run` answers.
fn new_verb(run: &Run, a: &[&str]) -> Option<i32> {
    Some(match a {
        ["prepare", m, p, n, k] => yes(new::prepare(run, m, p, n, k, "")),
        ["prepare", m, p, n, k, pin] => yes(new::prepare(run, m, p, n, k, pin)),
        ["hold", p] => {
            new::hold(run, p);
            0
        }
        _ => return None,
    })
}

/// The `wt/state.rs` verbs (P7b): a tree's tmux state and the reasons it is held, occupied or
/// reapable. None for any other verb, which `run` answers.
fn state_verb(run: &Run, a: &[&str]) -> Option<i32> {
    Some(match a {
        ["live-sessions"] => print_lines(state::live_sessions(run)),
        ["work-reason", p] => match state::work_reason(run, p) {
            Work::Safe => 0,
            Work::Held(r) => {
                print_lines([r]);
                1
            }
            Work::NotATree(r) => {
                print_lines([r]);
                2
            }
        },
        ["occupied-reason", p] => reason(state::occupied_reason(run, p)),
        ["reap-reason", p] => reason(state::reap_reason(run, p)),
        ["idle-prompt", p] => one(state::idle_prompt(run, p).map(|(srv, pids)| {
            std::iter::once(srv)
                .chain(pids)
                .collect::<Vec<_>>()
                .join(" ")
        })),
        ["state", p] => {
            let (word, why) = state::state(run, p);
            print_lines([format!("{word}\t{why}")])
        }
        ["gc-states"] => print_lines([state::GC_STATES.join(" ")]),
        _ => return None,
    })
}

/// The `wt/rows.rs`, `slots.rs`, `recycle.rs` and `pane.rs` verbs (P7c). None for any other verb.
fn rows_verb(run: &Run, a: &[&str]) -> Option<i32> {
    Some(match a {
        ["worktrees-of", m] => print_lines(
            rows::worktrees_of(m)
                .into_iter()
                .map(|(p, b)| format!("{p}\t{b}")),
        ),
        ["slot-candidates", r, m] => print_lines(
            slots::candidates(run, r, m)
                .into_iter()
                .map(|n| n.to_string()),
        ),
        ["next-slot", r, m, rest @ ..] => {
            let cands: Vec<u64> = match rest {
                ["--", given @ ..] => given.iter().filter_map(|c| c.parse().ok()).collect(),
                _ => slots::candidates(run, r, m),
            };
            let (n, recycle) = slots::next_slot(run, r, m, &cands);
            print_lines([format!(
                "{n}\t{}",
                if recycle { "recycle" } else { "fresh" }
            )])
        }
        ["recycle", p, n, base] => recycle::run(run, p, n, base),
        ["run", f] => pane::run_file(f),
        _ => return None,
    })
}
