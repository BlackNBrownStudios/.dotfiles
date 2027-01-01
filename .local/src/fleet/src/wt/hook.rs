//! `wt hook create` and `wt hook remove`: Claude Code's WorktreeCreate and WorktreeRemove hooks
//! (`.claude/fleet/settings.json` runs them), the payload JSON on stdin.
//!
//! Create puts the worktrees the harness makes on its own (Agent `isolation: "worktree"`, `--worktree`,
//! background sessions) at `~/.worktrees/<repo>-<name>`, the flat layout `wt new` uses; without it the
//! harness nests them at `<repo>/.claude/worktrees/<name>`, where they dirty the project and are never
//! reaped. A command hook prints the absolute path on stdout and nothing else: the harness reads stdout
//! as the path (the hookSpecificOutput JSON shape is for HTTP hooks only; printed here, the harness took
//! its last line `}` as the path and aborted). Git's chatter goes to stderr; a non-zero exit aborts the
//! creation with stderr as the message. The branch is reused when it exists, else made at the caller's
//! HEAD: a subagent sees its parent's checkout, not the remote tip.
//!
//! Remove reaps the tree in process ([`reap::reap_tree`], the only code that removes a worktree): a
//! dirty, unlanded or occupied tree is refused, exit 1 with the reason, and waits for the nightly gc.

use super::new::to_stderr;
use super::reap;
use super::recycle::warn;
use super::run::Run;
use agent_core::forge::remote::{git, git_cmd};
use fleet_base::json::{self, Value};

/// `wt hook <create|remove>`.
pub fn run(run: &mut Run, args: &[&str]) -> i32 {
    let raw = std::io::read_to_string(std::io::stdin()).unwrap_or_default();
    let payload = json::parse(&raw).unwrap_or(Value::Null);
    match args {
        ["create"] => create(&payload),
        ["remove"] => remove(run, &payload),
        _ => {
            eprintln!("wt: usage: wt hook <create|remove> (the payload JSON on stdin)");
            2
        }
    }
}

/// The tree's path for a worktree `name` of the repo whose git common dir is `common`: the common dir
/// is the main checkout's `.git` even from a linked worktree, so a subagent spawned from
/// `~/.worktrees/platform-agent-7` still names `platform`; a leading dot is dropped (`.dotfiles`).
fn tree_path(home: &str, common: &str, name: &str) -> String {
    let main = std::path::Path::new(common)
        .parent()
        .map(agent_core::paths::base_name)
        .unwrap_or_default();
    format!("{home}/.worktrees/{}-{name}", main.trim_start_matches('.'))
}

fn create(p: &Value) -> i32 {
    let (name, branch, cwd) = (p.str_at("name"), p.str_at("branch"), p.str_at("cwd"));
    if name.is_empty() || cwd.is_empty() {
        eprintln!("wt hook create: the payload names no name or cwd");
        return 1;
    }
    let Some(common) = git(
        cwd,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    ) else {
        eprintln!("wt hook create: {cwd} is not in a git repo");
        return 1;
    };
    let path = tree_path(&fleet_base::var("HOME"), &common, name);
    // A resumed session asks for the same worktree again: hand back the one that is there.
    let listed = git(cwd, &["worktree", "list", "--porcelain"]).unwrap_or_default();
    if listed.lines().any(|l| l == format!("worktree {path}")) {
        println!("{path}");
        return 0;
    }
    if let Some(dir) = std::path::Path::new(&path).parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let mut add: Vec<&str> = vec!["worktree", "add"];
    let local = format!("refs/heads/{branch}");
    let at = path.as_str();
    if p.at("detach").truthy() || branch.is_empty() {
        add.extend(["--detach", at, "HEAD"]);
    } else if super::git_ok(cwd, &["show-ref", "--verify", "--quiet", &local]) {
        add.extend([at, branch]);
    } else {
        add.extend(["-b", branch, at, "HEAD"]);
    }
    if !fleet_base::succeeds(to_stderr(&mut git_cmd(cwd, &add))) {
        eprintln!("wt hook create: git worktree add failed for {path}");
        return 1;
    }
    println!("{path}");
    0
}

fn remove(run: &mut Run, p: &Value) -> i32 {
    let arg = p.str_at("worktree_path");
    if arg.is_empty() || !std::path::Path::new(arg).is_dir() {
        return 0;
    }
    let Some(path) = reap::realpath(arg) else {
        return 0;
    };
    match reap::reap_tree(run, &path, false) {
        Ok(line) => {
            eprintln!("{line}");
            0
        }
        Err(why) => {
            warn(run, &why);
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tree_is_named_for_the_main_checkout_without_its_dot() {
        assert_eq!(
            tree_path("/h", "/h/.dotfiles/.git", "t1"),
            "/h/.worktrees/dotfiles-t1"
        );
        assert_eq!(
            tree_path("/h", "/src/platform/.git", "agent-a1"),
            "/h/.worktrees/platform-agent-a1"
        );
    }
}
