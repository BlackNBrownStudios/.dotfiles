//! The `wt` binary: the worktree panel's verbs and its picker. Ported from
//! `.local/src/tmux/worktree.sh` (P8, ar-11692).

use super::state::PANEL;
use super::{archive, done, hook, new, orphans, pane, reap, rows};
use crate::panel;
use std::process::{Command, Stdio};

const USAGE: &str = "\
wt - the worktree panel.

Usage: wt [verb]

Verbs:
  new [-c <dir>] [--server <name>] [--detach] [--claude] [--host <worker>] [--base <commit>]
                    cut a fresh worktree off the repo containing <dir> (default $PWD), open a
                    tmux session rooted in it on the agent world, and land there. Reuses the
                    lowest IDLE agent-N before cutting a new one. --server opens it on that
                    tmux server, --detach without going there, --claude starts Claude in it,
                    --host runs it on a fleet worker, --base cuts from that commit.  [Prefix+F]
  (no verb)         pick a worktree. Enter lands in its session, ctrl-n cuts a new one,
                    ctrl-x reaps the row under the cursor, ctrl-r reloads.
  done [<name>]     THE CLEANUP. Kill this worktree's session and reap the worktree, in one
                    go, safe to run FROM INSIDE that session.                       [Prefix+X]
                    From a Claude session in it, the kill waits for that session's Stop hook
                    (wind-down arm); otherwise it is a timed job on the tmux server.
  reap [<path>]     remove one worktree, but ONLY when it is clean, landed (merged or pushed)
                    and has no live tmux session. Refuses with the reason otherwise. There is
                    no --force.
  revive <path> [--branch <b>]
                    put a reaped worktree back at <path> (directly under $WT_ROOT), on <b>
                    when it is still here, on its trunk remote or on origin, else on a new
                    branch off the trunk, so a conversation that ran there can resume.
  revive <file.bundle>
                    put an archived tree back at its old path from its bundle, its
                    uncommitted work back in the files. The bundle stays.
  archive <path|name>
                    save a HELD tree (nobody in it, work on no remote) to a verified bundle
                    in the archive store (worktrees/<repo>/), uncommitted work included, then
                    remove it. Refuses a landed or claimed tree. rc 1 kept, 2 failed.
  bundle-state <file.bundle>
                    whether the commits a bundle holds have landed: `landed`,
                    `unlanded<TAB><what><TAB><branch>` or `unknown<TAB><why>`, rc 0, 1, 2.
  gc [<repo>] [-n] [--tsv]
                    reap every eligible worktree and NAME the ones it kept, one state word per
                    tree (README: \"Worktree states\"). --tsv prints state, action, name, path,
                    reason per tree and no total.
  hook create|remove
                    Claude Code's WorktreeCreate and WorktreeRemove hooks, the payload on stdin:
                    create prints the path of ~/.worktrees/<repo>-<name>, remove reaps the tree.
  orphans [-n]      end every orphan daemon whose editor is gone, and name each by pid.
  --list            the picker's rows, TSV.
  preview <path>    the picker's preview pane for one worktree.
  --help, -h        this text

THE WORKTREE IS THE AGENT. `agent-N` is the Nth worktree alive right now: allocated by `new`,
freed by `reap`, and reused once free. The layout is flat and the basename carries the
identity: ~/.worktrees/<repo>-agent-N is also the tmux session name, which agent-panel parses
into project <repo> and agent N.
";

/// `wt <verb> [args]`.
pub fn run(args: &[String]) -> i32 {
    panel::ensure_local_bin();
    // The slot claims of this run are not another `wt new` preparing it (slots::me).
    std::env::set_var("WT_SELF_PID", std::process::id().to_string());
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a.as_slice() {
        [] => pick(),
        ["--list"] => crate::core_cli::print_lines(rows::list()),
        ["new", rest @ ..] => new::new(rest),
        ["_prepare", m, p, n, k, rest @ ..] if rest.len() <= 2 => new::pane(
            m,
            p,
            n,
            k,
            rest.first().copied().unwrap_or(""),
            rest.get(1).copied().unwrap_or(""),
        ),
        ["_recycle", p, n, base] => super::recycle::run(p, n, base),
        ["done", rest @ ..] => done::done(rest),
        ["reap", rest @ ..] => reap::reap(rest),
        ["revive", rest @ ..] => reap::revive(rest),
        ["archive", rest @ ..] => archive::archive(rest),
        ["bundle-state", rest @ ..] => archive::bundle_state(rest),
        ["gc", rest @ ..] => done::gc(rest),
        ["hook", rest @ ..] => hook::run(rest),
        ["orphans", ..] => orphans::run(&args[1..]),
        ["preview", p] => crate::core_cli::print_lines(rows::preview(p)),
        ["layout-next"] => {
            println!("{}", panel::layout_next(PANEL));
            0
        }
        ["-h" | "--help"] => {
            crate::out(USAGE);
            0
        }
        [v, ..] => panel::fail(PANEL, &format!("unknown verb: {v} (try --help)")),
    }
}

/// The picker: enter lands in the row's session.
fn pick() -> i32 {
    if crate::which("fzf").is_none() {
        return panel::fail(PANEL, "fzf is not on PATH");
    }
    let me = panel::me(PANEL);
    let layout = match panel::layout_args(PANEL, "stacked", &format!("{me} layout-next")) {
        Ok(l) => l,
        Err(e) => return panel::fail(PANEL, &e),
    };
    let mut args: Vec<String> = panel::FZF_BASE.iter().map(|s| s.to_string()).collect();
    args.extend([
        "--with-nth=5".into(),
        "--prompt=worktree > ".into(),
        "--header=enter land | ctrl-n new | ctrl-x reap | ctrl-r reload".into(),
        format!("--bind=ctrl-n:become({me} new)"),
        format!("--bind=ctrl-x:execute({me} reap {{1}} || (printf '\\n[any key]'; read -r -n1))+reload({me} --list)"),
        format!("--bind=ctrl-r:reload({me} --list)"),
    ]);
    args.extend(layout);
    args.push(format!("--preview={me} preview {{1}}"));
    let mut fzf = Command::new("fzf");
    fzf.args(&args).stdin(Stdio::piped()).stdout(Stdio::piped());
    let Ok(mut child) = fleet_base::spawn(&mut fzf) else {
        return panel::fail(PANEL, "fzf would not start");
    };
    if let Some(mut w) = child.stdin.take() {
        let _ = std::io::Write::write_all(&mut w, (rows::list().join("\n") + "\n").as_bytes());
    }
    let picked = child
        .wait_with_output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    match picked.trim_end_matches('\n').split('\t').next() {
        Some(path) if !path.is_empty() => land(path),
        _ => 0,
    }
}

/// Land in the session of the tree at `path`, on the agent world when it lives there.
fn land(path: &str) -> i32 {
    if !std::path::Path::new(path).is_dir() {
        return panel::fail(PANEL, &format!("no such worktree: {path}"));
    }
    let name = agent_core::paths::base_name(std::path::Path::new(path));
    if let Some(world) = pane::agent_world(&name) {
        std::env::set_var("WT_SERVER", world);
    }
    if !new::ensure_session(&name, path) {
        return panel::fail(PANEL, &format!("could not create session {name}"));
    }
    pane::focus(&name)
}
