//! `agent-core wt <verb>`: `wt`'s repo plumbing for its bash ([`crate::wt`]). A yes-or-no verb answers
//! by its exit code alone (0 yes, 1 no); a verb that names something prints it, one a line.
//!
//! - `ready`: exit 0, so `wt` can tell this group is in the agent-core it runs (a build behind its bash
//!   would answer every yes-or-no verb no, and an editor or process check read no as nothing inside)
//! - `trunk-remote <repo>`: the remote the repo lands on
//! - `default-branch <repo>`, `base-ref <repo> <branch>`: the trunk's name and the ref to cut from (1: none)
//! - `branch-name <repo> <n> [<stamp>]`: a fresh `agent-<n>-<stamp>` branch name (stamp: now, UTC)
//! - `submodule-unfilled <dir>`, `submodule-pushed <dir> [<rev>]`, `editor-open <path>`
//! - `dirty-count <path>`: the count of uncommitted work; 1 and git's first error line when status fails
//! - `srt-masks`, `srt-unmask <path>`: srt's mask names; delete a tree's untracked placeholders
//! - `landed <path> <base>`, `in-merged-pr <dir> <branch> <rev>`, `merged-pr-heads <dir> <branch>`
//! - `scan-warm <file> [<main>...]`: read the PR store once into the scan file `WT_SCAN_FILE` names
//! - `submodule-list <path>` (`<name> TAB <path>`), `empty-submodules <path>`,
//!   `heal-submodule-urls <path>`
//! - `pids-inside <path> [exe]`: pids whose cwd (or executable) is the path or below
//! - `current-server`, `live-sessions`, `session-server <name>` (1: none), `pane-inside <path>`: tmux on
//!   every server; wt's own calls go to `WT_SERVER`, else `$TMUX`'s
//! - `orphans-inside <path>`, `end-orphans <path>`, `end-leftovers <path>`, `await-exit <pid>...`
//! - `orphans [-n]`: end every orphan on this node, a Unity daemon with no editor and what a closed pane left ([`crate::wt::orphans`])
//! - `work-reason <path>` (0 safe, 1 held, 2 no worktree), `occupied-reason <path>`, `reap-reason <path>`
//!   (1 with the reason), `foreign-lock <path>` (0 with its reason), `idle-prompt <path>` (`<server> <pid>...`)
//! - `whole-dir <path>`: what a tree git holds no worktree entry for is, a husk or a clone under the root (1: neither);
//!   `bundle-refusal <path>`: why a bundle would not save it whole (1: it would)
//! - `state <path>` (`<state> TAB <reason>`), `gc-states`: the gc state words
//! - `list`, `preview <path>`, `scan-repos`, `worktrees-of <main>` (`<path> TAB <branch>`): the picker
//! - `lock <path>` (waits `WT_LOCK_WAIT`), `repo-lock <repo>`, `repo-unlock <repo>`,
//!   `slot-take <name>`, `slot-claim <name> <repo>`, `slot-drop <name>`, `slot-claimed <name>`: locks
//!   and claims, held as the `wt` run (`WT_SELF_PID`)
//! - `slot-candidates <repo> <main>`, `next-slot <repo> <main> [-- <candidate>...]` (`N TAB fresh|recycle`)
//! - `recycle <path> <n> <base>`; `agent-world [<session>]`, `focus <session>`, `pane-cmd <dir>` (the
//!   command on stdin; prints the pane's command and its file), `run <file>`
//! - `new [-c <dir>] [--server <name>] [--detach] [--claude] [--host <worker>] [--base <commit>]`: `wt new`,
//!   which worktree.sh execs; `prepare <main> <path> <n> <recycle|fresh> [<commit>]`: its slow half, the
//!   fetch and the cut; `prepare-pane <main> <path> <n> <kind> [<cmd>] [<commit>]`: the first pane of a
//!   session `new` opened inside tmux (`wt _prepare`); `hold <path>`, `ensure-session <name> <dir>`

use super::{print_lines, usage};
use crate::wt::merged::{self, Scan};
use crate::wt::orphans;
use crate::wt::repo::{self, Masks};
use crate::wt::state::{self, Work};
use crate::wt::{clone, new, pane, recycle, rows, slots};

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
    "wt: trunk-remote, default-branch, base-ref, branch-name, dirty-count, srt-masks, srt-unmask, \
     submodule-pushed, submodule-unfilled, submodule-list, empty-submodules, \
     heal-submodule-urls, editor-open, pids-inside, landed, in-merged-pr, merged-pr-heads, scan-warm, \
     current-server, live-sessions, session-server, pane-inside, orphans-inside, end-orphans, orphans, end-leftovers, \
     await-exit, work-reason, occupied-reason, reap-reason, whole-dir, bundle-refusal, foreign-lock, idle-prompt, state, gc-states, list, \
     preview, scan-repos, worktrees-of, lock, repo-lock, repo-unlock, slot-take, slot-claim, slot-drop, \
     slot-claimed, slot-candidates, next-slot, recycle, agent-world, focus, pane-cmd, run, new, prepare, prepare-pane, \
     hold or ensure-session, with their arguments";

pub fn run(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a.as_slice() {
        ["trunk-remote", r] => print_lines([repo::trunk_remote(r)]),
        ["default-branch", r] => one(repo::default_branch(r)),
        ["base-ref", r, b] => one(repo::base_ref(r, b)),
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
        ["srt-unmask", p] => {
            repo::srt_unmask(p, &Masks::default());
            0
        }
        ["submodule-pushed", d] => yes(repo::submodule_pushed(d, "HEAD")),
        ["submodule-pushed", d, rev] => yes(repo::submodule_pushed(d, rev)),
        ["submodule-unfilled", d] => yes(repo::submodule_unfilled(d)),
        ["submodule-list", p] => print_lines(
            repo::submodule_list(p)
                .into_iter()
                .map(|(n, s)| format!("{n}\t{s}")),
        ),
        ["empty-submodules", p] => print_lines(repo::empty_submodules(p)),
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
        _ => new_verb(&a)
            .or_else(|| state_verb(&a))
            .or_else(|| rows_verb(&a))
            .unwrap_or_else(|| usage(USAGE)),
    }
}

/// The `wt/new.rs` verbs (P7d): `wt new` and the halves of it a pane, reap and archive call. None for
/// any other verb, which `run` answers.
fn new_verb(a: &[&str]) -> Option<i32> {
    Some(match a {
        ["new", rest @ ..] => new::new(rest),
        ["prepare", m, p, n, k] => yes(new::prepare(m, p, n, k, "")),
        ["prepare", m, p, n, k, pin] => yes(new::prepare(m, p, n, k, pin)),
        ["prepare-pane", m, p, n, k] => new::pane(m, p, n, k, "", ""),
        ["prepare-pane", m, p, n, k, cmd] => new::pane(m, p, n, k, cmd, ""),
        ["prepare-pane", m, p, n, k, cmd, pin] => new::pane(m, p, n, k, cmd, pin),
        ["hold", p] => {
            new::hold(p);
            0
        }
        ["ensure-session", name, dir] => yes(new::ensure_session(name, dir)),
        _ => return None,
    })
}

/// The `wt/state.rs` verbs (P7b): a tree's tmux state and the reasons it is held, occupied or
/// reapable. None for any other verb, which `run` answers.
fn state_verb(a: &[&str]) -> Option<i32> {
    Some(match a {
        ["current-server"] => print_lines([state::current_server()]),
        ["live-sessions"] => print_lines(state::live_sessions()),
        ["session-server", name] => one(state::session_server(name)),
        ["pane-inside", p] => yes(state::pane_inside(p)),
        ["orphans-inside", p] => print_lines(state::orphans_inside(p)),
        ["end-orphans", p] => yes(state::end_orphans(p)),
        ["orphans", opts @ ..] => {
            orphans::run(&opts.iter().map(|o| o.to_string()).collect::<Vec<_>>())
        }
        ["end-leftovers", p] => yes(state::end_leftovers(p)),
        ["await-exit", pids @ ..] => {
            state::await_exit(&pids.iter().map(|p| p.to_string()).collect::<Vec<_>>());
            0
        }
        ["work-reason", p] => match state::work_reason(p) {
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
        ["occupied-reason", p] => reason(state::occupied_reason(p)),
        ["reap-reason", p] => reason(state::reap_reason(p)),
        ["whole-dir", p] => one(clone::whole_dir(p)),
        ["bundle-refusal", p] => one(clone::bundle_refusal(p)),
        ["foreign-lock", p] => one(state::foreign_lock(p)),
        ["idle-prompt", p] => one(state::idle_prompt(p).map(|(srv, pids)| {
            std::iter::once(srv)
                .chain(pids)
                .collect::<Vec<_>>()
                .join(" ")
        })),
        ["state", p] => {
            let (word, why) = state::state(p);
            print_lines([format!("{word}\t{why}")])
        }
        ["gc-states"] => print_lines([state::GC_STATES.join(" ")]),
        _ => return None,
    })
}

/// The `wt/rows.rs`, `slots.rs`, `recycle.rs` and `pane.rs` verbs (P7c). None for any other verb.
fn rows_verb(a: &[&str]) -> Option<i32> {
    Some(match a {
        ["list"] => print_lines(rows::list()),
        ["preview", p] => print_lines(rows::preview(p)),
        ["scan-repos"] => print_lines(rows::scan_repos_env()),
        ["worktrees-of", m] => print_lines(
            rows::worktrees_of(m)
                .into_iter()
                .map(|(p, b)| format!("{p}\t{b}")),
        ),
        ["slot-candidates", r, m] => {
            print_lines(slots::candidates(r, m).into_iter().map(|n| n.to_string()))
        }
        ["next-slot", r, m, rest @ ..] => {
            let cands: Vec<u64> = match rest {
                ["--", given @ ..] => given.iter().filter_map(|c| c.parse().ok()).collect(),
                _ => slots::candidates(r, m),
            };
            let (n, recycle) = slots::next_slot(r, m, &cands);
            print_lines([format!(
                "{n}\t{}",
                if recycle { "recycle" } else { "fresh" }
            )])
        }
        ["recycle", p, n, base] => match recycle::recycle(p, n, base) {
            Ok(()) => 0,
            Err(e) => {
                if !e.is_empty() {
                    recycle::warn(&e);
                }
                1
            }
        },
        ["agent-world"] => one(pane::agent_world("")),
        ["agent-world", s] => one(pane::agent_world(s)),
        ["focus", s] => pane::focus(s),
        ["pane-cmd", dir] => {
            let mut cmd = String::new();
            let _ = std::io::Read::read_to_string(&mut std::io::stdin(), &mut cmd);
            if cmd.is_empty() {
                return Some(print_lines([String::new(), String::new()]));
            }
            match pane::pane_cmd(&cmd, dir) {
                Ok((run, file)) => print_lines([run, file]),
                Err(e) => {
                    eprintln!("agent-core wt pane-cmd: {e}");
                    1
                }
            }
        }
        ["run", f] => pane::run_file(f),
        _ => return lock_verb(a),
    })
}

/// The lock and claim verbs of `wt new`.
fn lock_verb(a: &[&str]) -> Option<i32> {
    use std::path::Path;
    Some(match a {
        ["lock", p] => yes(slots::lock(Path::new(p))),
        ["repo-lock", r] => yes(slots::lock(&slots::repo_lock_path(r))),
        ["repo-unlock", r] => {
            slots::unlock(&slots::repo_lock_path(r));
            0
        }
        ["slot-take", n] => yes(slots::slot_take(n)),
        ["slot-claim", n, r] => {
            let taken = slots::slot_take(n);
            if taken {
                slots::unlock(&slots::repo_lock_path(r));
            }
            yes(taken)
        }
        ["slot-drop", n] => {
            slots::unlock(&slots::claim_path(n));
            0
        }
        ["slot-claimed", n] => yes(slots::slot_claimed(n)),
        _ => return None,
    })
}
