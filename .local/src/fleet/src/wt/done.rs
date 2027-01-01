//! `wt done` and `wt gc`: kill a tree's session and reap it, safe to run from inside that session;
//! and reap every eligible tree, naming each one kept by its state word. Ported from
//! worktree-done.sh (P8, ar-11692).
//!
//! `done` cannot report after it kills its own terminal, so the deferred reap writes to the wt
//! store's `done.log`, as wind-down's fire does to its own.

use super::merged;
use super::new::{in_tmux, local_tool};
use super::reap::{
    fetch_pruned, name_of, pwd, realpath, reap_tree, tool_word, work_reason_fetched,
};
use super::recycle::warn;
use super::state::{self, Work};
use super::{git_ok, repo, rows};
use agent_core::forge::remote::{git, main_checkout};
use std::path::Path;
use std::process::{Command, Stdio};

/// `done [<name|path>]`.
pub fn done(args: &[&str]) -> i32 {
    match run_done(args) {
        Ok(Some(line)) => {
            println!("{line}");
            0
        }
        Ok(None) => 0,
        Err(m) if m.is_empty() => 1,
        Err(m) => {
            warn(&m);
            1
        }
    }
}

fn run_done(args: &[&str]) -> Result<Option<String>, String> {
    let target = args.first().map_or_else(pwd, |a| a.to_string());
    // A bare name means a worktree.
    let path = if target.contains('/') {
        realpath(&target)
    } else {
        realpath(&format!("{}/{target}", rows::root()))
    }
    .filter(|p| Path::new(p).is_dir())
    .ok_or_else(|| format!("no such worktree: {target}"))?;
    // A main checkout and a clone stop here too: done closes the session by name, and a clone's name
    // is its repo's session.
    let path = git(&path, &["rev-parse", "--show-toplevel"])
        .ok_or_else(|| format!("not inside a git worktree: {target}"))?;
    if !agent_core::forge::remote::is_linked_checkout(&path) {
        return Err(if super::clone::is_root_clone(&path) {
            format!(
                "{target} is a clone, not a worktree: wt reap removes it once its work has landed"
            )
        } else {
            format!("not inside a linked worktree: {target}")
        });
    }
    let name = name_of(&path);
    if let Work::Held(r) | Work::NotATree(r) = work_reason_fetched(&path) {
        return Err(format!("kept {name}: {r}"));
    }
    let other = other_agent(&name).map_err(|()| {
        format!("kept {name}: agent-panel could not say whether another window runs an agent")
    })?;
    if let Some((window, pane, harness)) = other {
        return Err(format!("kept {name}: window {window} (pane {pane}) still runs {harness}; close only this window, then run done from the last one"));
    }
    if !in_tmux() && state::session_server(&name).is_none() {
        return reap_tree(&path, false).map(Some);
    }
    if arm(&path, &name) {
        let log = agent_core::store::path("spin-down").join("fire.log");
        return Ok(Some(format!("done: armed {name}; its session closes at the next clean Stop, then its worktree is reaped unless something still holds it (log: {})", log.display())));
    }
    let log = agent_core::store_write_dir!("wt")
        .map_err(|e| e.to_string())?
        .join("done.log")
        .display()
        .to_string();
    if let Some(dir) = Path::new(&log).parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let me = crate::panel::me("wt");
    let job = format!(
        "{{ sleep 1; {}; {me} reap --after-kill {}; }} >> {} 2>&1; true",
        close_cmd(&name),
        fleet_base::quoted(&path),
        fleet_base::quoted(&log)
    );
    if !super::new::ok(state::tmux(None).args(["run-shell", "-b", "-c", "/", &job])) {
        return Err("could not schedule the teardown on the tmux server".into());
    }
    Ok(Some(format!("done: killing {name}, then reaping its worktree unless something still holds it (log: {log})")))
}

/// The first other pane of session `name` that runs an agent: `(window, pane, harness)`, None when
/// there is none or no session; Err when agent-panel cannot say.
fn other_agent(name: &str) -> Result<Option<(String, String, String)>, ()> {
    let Some(srv) = state::session_server(name) else {
        return Ok(None);
    };
    let me = fleet_base::env_set("TMUX_PANE")
        .map(|p| format!("{}/{p}", state::current_server()))
        .unwrap_or_default();
    let mut c = Command::new("agent-panel");
    c.args(["list", "--json"])
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    let out = fleet_base::output(&mut c)
        .ok()
        .filter(|o| o.status.success())
        .ok_or(())?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    Ok(text
        .lines()
        .filter_map(fleet_base::json::parse)
        .find_map(|row| {
            let s = |k: &str| row.str_at(k).to_string();
            (s("server") == srv && s("tmux_session") == name && s("pane") != me).then(|| {
                let window = s("target").rsplit(':').next().unwrap_or("").to_string();
                let pane = s("pane").rsplit('/').next().unwrap_or("").to_string();
                let harness = Some(s("harness"))
                    .filter(|h| !h.is_empty())
                    .unwrap_or_else(|| "claude".into());
                (window, pane, harness)
            })
        }))
}

/// From a Claude session in the tree's own session, with its pane in the tree: arm its wind-down,
/// so the session closes at its next clean Stop. False when any of that does not hold.
fn arm(path: &str, name: &str) -> bool {
    let (Some(_), Some(pane)) = (
        fleet_base::env_set("CLAUDE_CODE_SESSION_ID"),
        fleet_base::env_set("TMUX_PANE"),
    ) else {
        return false;
    };
    if !path.starts_with(&format!("{}/", rows::root())) {
        return false;
    }
    let ask = |f: &str| {
        fleet_base::output(state::tmux(None).args(["display-message", "-p", "-t", &pane, f]))
            .map(|o| String::from_utf8_lossy(&o.stdout).trim_end().to_string())
            .unwrap_or_default()
    };
    let cwd = ask("#{pane_current_path}");
    if ask("#{session_name}") != name || cwd.is_empty() {
        return false;
    }
    if git(&cwd, &["rev-parse", "--show-toplevel"]).as_deref() != Some(path) {
        return false;
    }
    super::new::ok(
        Command::new(local_tool("bin/wind-down"))
            .args(["arm", "--session"])
            .stdout(Stdio::null()),
    )
}

/// The tmux-close line that ends session `name`, naming its server when it is not this one.
fn close_cmd(name: &str) -> String {
    let on = match state::session_server(name) {
        Some(srv) if srv != state::current_server() => format!("-L '{srv}' "),
        _ => String::new(),
    };
    format!("{} {on}session '{name}'", tool_word("bin/tmux-close"))
}

/// Delete the merged local branches of `main` that wt's cuts left (no tree on them): one line each.
fn prune_branches(main: &str, dry: bool) -> Vec<String> {
    let Some(base) = repo::default_branch(main).and_then(|d| repo::base_ref(main, &d)) else {
        return Vec::new();
    };
    let out = git(
        main,
        &[
            "branch",
            "--merged",
            &base,
            "--format=%(refname:short) %(worktreepath)",
        ],
    )
    .unwrap_or_default();
    out.lines()
        .filter_map(|l| match l.split_once(' ').unwrap_or((l, "")) {
            (b, "") if !b.is_empty() => Some(b.to_string()),
            _ => None,
        })
        .filter(|b| b.starts_with("worktree-agent-") || is_agent_branch(b))
        .map(|b| {
            if dry {
                format!("would delete {b}")
            } else if git_ok(main, &["branch", "-d", &b]) {
                format!("deleted {b}")
            } else {
                format!("kept {b}")
            }
        })
        .collect()
}

/// `agent-<n>` or `agent-<n>-<yymmdd>-<hhmmss><anything>`, the branches `wt new` cuts.
fn is_agent_branch(b: &str) -> bool {
    let Some(rest) = b.strip_prefix("agent-") else {
        return false;
    };
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return false;
    }
    let tail = &rest.as_bytes()[digits..];
    let num = |s: &[u8]| s.iter().all(u8::is_ascii_digit);
    tail.is_empty()
        || (tail.len() >= 14
            && tail[0] == b'-'
            && num(&tail[1..7])
            && tail[7] == b'-'
            && num(&tail[8..14]))
}

/// Every tree under the root, a dot dir only when it is a linked checkout. Trees cut from a
/// submodule come first: reaping the parent first would orphan their git dir.
fn all_trees() -> Vec<String> {
    let mut dirs: Vec<String> = std::fs::read_dir(rows::root())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .filter(|p| !name_of(&p.display().to_string()).starts_with('.') || p.join(".git").is_file())
        .map(|p| p.display().to_string())
        .collect();
    dirs.sort();
    let sub = |d: &String| {
        std::fs::read_to_string(Path::new(d).join(".git")).is_ok_and(|g| {
            g.trim_end().strip_prefix("gitdir: ").is_some_and(|g| {
                g.find("/modules/")
                    .is_some_and(|i| g[i + 9..].contains("/worktrees/"))
            })
        })
    };
    let (mut first, later): (Vec<_>, Vec<_>) = dirs.into_iter().partition(sub);
    first.extend(later);
    first
}

/// A claimed tree whose session is an idle prompt: close it (or say it would) and judge again.
/// `(state, action, reason)`, None when it is no idle prompt.
fn gc_idle(path: &str, reason: &str, dry: bool) -> Option<(String, String, String)> {
    let (srv, pids) = state::idle_prompt(path)?;
    if dry {
        let then = match reason.strip_prefix("its tmux session is live") {
            Some(rest) => format!("reaped if nothing else is in it{rest}"),
            None => reason.to_string(),
        };
        return Some((
            "claimed".into(),
            "would close".into(),
            format!("an idle prompt, then {then}"),
        ));
    }
    let mut c = Command::new(local_tool("bin/tmux-close"));
    c.args(["-L", &srv, "session", &state::session_name(path)])
        .stdin(Stdio::null());
    match fleet_base::output(&mut c) {
        Ok(o) if o.status.success() => {}
        r => {
            let out = r.map_or_else(
                |e| e.to_string(),
                |o| {
                    format!(
                        "{}{}",
                        String::from_utf8_lossy(&o.stdout),
                        String::from_utf8_lossy(&o.stderr)
                    )
                },
            );
            return Some((
                "claimed".into(),
                "kept".into(),
                out.trim_end().replace('\n', " "),
            ));
        }
    }
    fleet_base::await_exit(&pids);
    let (st, why) = state::state(path);
    let why = if why.is_empty() {
        why
    } else {
        format!("{why} ")
    };
    Some((
        st.into(),
        "kept".into(),
        format!("{why}(idle prompt closed)"),
    ))
}

/// `gc [<repo>] [-n] [--tsv]`.
pub fn gc(args: &[&str]) -> i32 {
    let (mut dry, mut tsv, mut repo) = (false, false, "");
    for a in args {
        match *a {
            "-n" | "--dry-run" => dry = true,
            "--tsv" => tsv = true,
            f if f.starts_with('-') => {
                warn(&format!("gc: unknown flag: {f}"));
                return 1;
            }
            r => repo = r,
        }
    }
    let (repo, cands) = match gc_targets(repo) {
        Ok(t) => t,
        Err(m) => {
            warn(&m);
            return 1;
        }
    };
    if cands.is_empty() {
        gc_none(&repo, dry, tsv);
        return 0;
    }
    let fetched = mains_of(cands.iter().filter(|path| {
        let pp = Path::new(path);
        !pp.is_symlink() && pp.join(".git").exists()
    }));
    fetch_pruned(&fetched);
    let Some(_scan) = ScanFile::open(&fetched) else {
        warn("no scan file for the head pass");
        return 1;
    };
    let rows: Vec<GcRow> = cands
        .iter()
        .map(|path| {
            let r = gc_row(path, dry);
            print_row(path, &r, tsv);
            r
        })
        .collect();
    let live = cands
        .iter()
        .zip(&rows)
        .filter(|(path, r)| r.st != "not-a-worktree" && !super::clone::is_root_clone(path));
    let pruned: Vec<String> = mains_of(live.map(|(path, _)| path))
        .iter()
        .flat_map(|m| {
            prune_branches(m, dry)
                .into_iter()
                .map(move |l| format!("{}: {l}", name_of(m)))
        })
        .collect();
    if tsv {
        pruned.iter().for_each(|l| eprintln!("{l}"));
    } else {
        gc_summary(&rows, &pruned, dry);
    }
    0
}

/// gc's trees: every tree under the root, or one repo's (its main checkout and its trees).
fn gc_targets(repo: &str) -> Result<(String, Vec<String>), String> {
    if repo.is_empty() {
        return Ok((String::new(), all_trees()));
    }
    if !Path::new(repo).is_dir() {
        return Err(format!("not a directory: {repo}"));
    }
    let m = main_checkout(repo).ok_or(format!("not inside a git repository: {repo}"))?;
    let m = m.display().to_string();
    let trees = rows::worktrees_of(&m)
        .into_iter()
        .map(|(path, _)| path)
        .collect();
    Ok((m, trees))
}

/// No tree to consider: prune the repo's branches all the same and say so.
fn gc_none(repo: &str, dry: bool, tsv: bool) {
    let p = crate::panel::palette();
    let mut inr = String::new();
    if !repo.is_empty() {
        for l in prune_branches(repo, dry) {
            eprintln!("{}: {l}", name_of(repo));
        }
        inr = format!(" in {repo}");
    }
    let hint = format!("{}  no worktrees to consider{inr}{}", p.dim, p.off);
    if tsv {
        eprintln!("{hint}");
    } else {
        println!("{hint}");
    }
}

/// The main checkouts of `paths`, each once, in first-seen order.
fn mains_of<'a>(paths: impl Iterator<Item = &'a String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for m in paths.filter_map(|path| main_checkout(path)) {
        let m = m.display().to_string();
        if !out.contains(&m) {
            out.push(m);
        }
    }
    out
}

/// One tree's gc verdict.
struct GcRow {
    st: String,
    action: String,
    reason: String,
    reaped: bool,
}

/// Judge one tree, close an idle prompt in it, and reap it when it is landed or a husk.
fn gc_row(path: &str, dry: bool) -> GcRow {
    let (st, reason) = state::state(path);
    let mut r = GcRow {
        st: st.into(),
        action: "kept".into(),
        reason,
        reaped: false,
    };
    if st == "claimed" {
        if let Some((s, a, why)) = gc_idle(path, &r.reason, dry) {
            (r.st, r.action, r.reason) = (s, a, why);
        }
    }
    match r.st.as_str() {
        "landed" | "husk" => {
            let ends = state::orphans_inside(path).join(",");
            if dry {
                (r.action, r.reaped) = ("would reap".into(), true);
            } else {
                match reap_tree(path, false) {
                    Ok(_) => (r.action, r.reaped) = ("reaped".into(), true),
                    Err(m) => r.reason = m,
                }
            }
            if !ends.is_empty() {
                let sep = if r.reason.is_empty() { "" } else { " " };
                r.reason = format!("{}{sep}(orphan daemon {ends})", r.reason);
            }
        }
        "not-a-worktree" => r.action = "skipped".into(),
        _ => {}
    }
    r
}

fn print_row(path: &str, r: &GcRow, tsv: bool) {
    let name = name_of(path);
    let GcRow {
        st, action, reason, ..
    } = r;
    if tsv {
        println!("{st}\t{action}\t{name}\t{path}\t{reason}");
        return;
    }
    let p = crate::panel::palette();
    let hue = if r.reaped { p.sel } else { p.inp };
    println!(
        "{hue}{action:<10}{}  {name:<28} {st:<14} {}{reason}{}",
        p.off, p.dim, p.off
    );
}

/// The pretty listing's tail: the pruned branches and the count by state.
fn gc_summary(rows: &[GcRow], pruned: &[String], dry: bool) {
    if !pruned.is_empty() {
        println!("\nbranches:\n{}", pruned.join("\n"));
    }
    let reaped = rows.iter().filter(|r| r.reaped).count();
    let skipped = rows.iter().filter(|r| r.st == "not-a-worktree").count();
    let by: Vec<String> = state::GC_STATES
        .iter()
        .map(|w| format!("{w} {}", rows.iter().filter(|r| r.st == *w).count()))
        .collect();
    let tail = if dry {
        " (dry run, nothing removed)"
    } else {
        ""
    };
    println!(
        "\n{reaped} of {} reapable, {} kept, {skipped} skipped; {}{tail}",
        rows.len(),
        rows.len() - reaped - skipped,
        by.join(", ")
    );
}

/// The head pass's scan file (`WT_SCAN_FILE`), warmed with the fetched mains and removed on drop.
struct ScanFile(String);

impl ScanFile {
    fn open(mains: &[String]) -> Option<ScanFile> {
        let file = std::env::temp_dir()
            .join(format!("wt-scan-{}", std::process::id()))
            .display()
            .to_string();
        std::fs::write(&file, "").ok()?;
        std::env::set_var("WT_SCAN_FILE", &file);
        let f = ScanFile(file);
        if !mains.is_empty() {
            let _ = merged::warm(&f.0, mains);
        }
        Some(f)
    }
}

impl Drop for ScanFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
        std::env::remove_var("WT_SCAN_FILE");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_branches_wt_cuts_are_pruned() {
        for b in [
            "agent-1",
            "agent-12-261231-153913",
            "agent-3-261231-153913-2",
        ] {
            assert!(is_agent_branch(b), "{b}");
        }
        for b in [
            "agent-",
            "agent-x",
            "agent-1-2612",
            "agent-1-feature",
            "main",
        ] {
            assert!(!is_agent_branch(b), "{b}");
        }
    }
}
