//! lower: CPUWeight=1 on each pid's tmux pane scope or agentctl unit and each agent scope under it,
//! recorded on the hold so its release restores it.
//!
//! It slows a consumer by its cgroup, not its nice: ananicy-cpp types bash and zsh nice -4 and
//! re-applies that to each new child, so a reniced bats run's new shells came back at -4
//! (2026-11-07: 583 threads reniced under 20 sessions, ni share stayed 0.4%). Nice only orders tasks
//! inside one cgroup; each tmux pane is its own systemd scope, so a CPUWeight on the scope holds for
//! every process in it, whatever its nice.

use super::{die, field, fm_set, need_resource, text::in_list, Ctx, Run};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;

/// 1 of the default 100: a held scope gets about 1% of a contended CPU, near nice 19's share.
const LOW_CPU_WEIGHT: &str = "CPUWeight=1";

/// The user units that are agent batch work: the tmux pane scopes, the agent session scopes
/// (claude-acct scope) and the agentctl units, as `prefix*suffix` globs. The
/// scopes `wt::orphans::PANE_SCOPES` names are among them.
const BATCH_UNITS: &[(&str, &str)] = &[
    ("tmux-spawn-", ".scope"),
    ("agent-", ".scope"),
    ("agentctl@", ".service"),
];

pub(super) fn batch_unit(u: &str) -> bool {
    BATCH_UNITS
        .iter()
        .any(|(p, s)| u.len() >= p.len() + s.len() && u.starts_with(p) && u.ends_with(s))
}

/// Why a process has no unit to lower.
#[derive(PartialEq, Debug)]
enum NoUnit {
    Gone,
    NotUser,
}

/// The user unit a process runs in, from its cgroup v2 path: the batch unit on it when there is
/// one (a run started with `systemd-run --scope` from a pane sits in a scope nested inside the
/// pane's), else the innermost .scope or .service.
fn unit_in(cgroup: &str, uid: u32) -> Result<String, NoUnit> {
    let path: Vec<&str> = cgroup
        .lines()
        .filter_map(|l| l.strip_prefix("0::"))
        .collect();
    let path = path.join("\n");
    if path.is_empty() {
        return Err(NoUnit::Gone);
    }
    let mark = format!("/user@{uid}.service/");
    let Some(at) = path.find(&mark) else {
        return Err(NoUnit::NotUser);
    };
    let (mut unit, mut batch) = ("", None);
    for part in path[at + mark.len()..].split('/') {
        if part.ends_with(".scope") || part.ends_with(".service") {
            if batch_unit(part) {
                batch.get_or_insert(part);
            } else {
                unit = part;
            }
        }
    }
    let unit = batch.unwrap_or(unit);
    if unit.is_empty() {
        return Err(NoUnit::NotUser);
    }
    Ok(unit.to_string())
}

fn unit_of(proc_root: &Path, pid: &str) -> Result<String, NoUnit> {
    let cg = std::fs::read(proc_root.join(pid).join("cgroup")).map_err(|_| NoUnit::Gone)?;
    unit_in(&String::from_utf8_lossy(&cg), crate::uid())
}

/// Every pid under `pid`, breadth first, from the kernel's children lists.
fn descendants(proc_root: &Path, pid: &str) -> Vec<String> {
    let (mut todo, mut all) = (
        std::collections::VecDeque::from([pid.to_string()]),
        Vec::new(),
    );
    while let Some(p) = todo.pop_front() {
        let Ok(rd) = std::fs::read_dir(proc_root.join(&p).join("task")) else {
            continue;
        };
        let mut tasks: Vec<_> = rd.flatten().map(|e| e.path().join("children")).collect();
        tasks.sort();
        for c in tasks {
            let Ok(b) = std::fs::read(&c) else { continue };
            let text = String::from_utf8_lossy(&b);
            let kids: Vec<String> = text
                .split('\n')
                .next()
                .unwrap_or("")
                .split_whitespace()
                .map(String::from)
                .collect();
            all.extend(kids.iter().cloned());
            todo.extend(kids);
        }
    }
    all
}

/// Record `unit` on the hold, then set its CPUWeight. Recorded before it is applied, so no
/// interrupted run leaves a unit lowered that the release does not know about; restoring a unit
/// that was never lowered is harmless. A unit systemctl refuses comes off the record again, so a
/// re-run tries it rather than reading "already". Whether it was lowered.
fn lower_unit(f: &Path, lowered: &mut String, unit: &str, what: &str) -> Result<bool, i32> {
    let before = lowered.clone();
    *lowered = if lowered.is_empty() {
        unit.to_string()
    } else {
        format!("{lowered},{unit}")
    };
    fm_set(f, &[("lowered", lowered)])?;
    let set = fleet_base::succeeds(Command::new("systemctl").args([
        "--user",
        "set-property",
        "--runtime",
        unit,
        LOW_CPU_WEIGHT,
    ]));
    if set {
        println!("lowered: {unit} ({what})");
        return Ok(true);
    }
    eprintln!("agent-hold lower: systemctl could not set CPUWeight on {unit}");
    *lowered = before;
    fm_set(f, &[("lowered", lowered)])?;
    Ok(false)
}

/// The hold file `lower` records on: one held, and not a claim.
fn lower_target(ctx: &Ctx, resource: &str, pids: &[String]) -> Result<PathBuf, i32> {
    need_resource(resource)?;
    if pids.is_empty() {
        // gate: none
        return Err(die(2, "agent-hold lower: name at least one pid"));
    }
    let f = ctx.file(resource);
    if !f.is_file() {
        return Err(die(1, format!("agent-hold: {resource} is not held; set it first, so its release restores what lower changes")));
    }
    // A claim is one session's use of a desktop, not a load hold, and its refresh rewrites the
    // file whole, so nothing recorded on it would survive to the release.
    if field(&f, "kind") == "claim" {
        // gate: none
        return Err(die(
            2,
            format!("agent-hold lower: {resource} is a claim, not a load hold"),
        ));
    }
    Ok(f)
}

/// The batch unit `pid` runs in, or the exit and why it is left alone.
fn pid_unit(ctx: &Ctx, pid: &str, me: Option<&str>) -> Result<String, (i32, String)> {
    if pid.is_empty() || !pid.bytes().all(|b| b.is_ascii_digit()) {
        return Err((2, format!("agent-hold lower: bad pid '{pid}'")));
    }
    let unit = match unit_of(&ctx.proc_root, pid) {
        Ok(u) => u,
        Err(NoUnit::Gone) => return Err((1, format!("agent-hold lower: no process {pid}"))),
        Err(NoUnit::NotUser) => {
            return Err((
                1,
                format!(
                "agent-hold lower: pid {pid} is not under this user's systemd manager; left alone"
            ),
            ))
        }
    };
    // Only units that are batch work: a desktop terminal's or app's scope is the human's, and
    // the caller's own pane would slow the pass that has to lift the hold.
    if !batch_unit(&unit) {
        return Err((1, format!("agent-hold lower: pid {pid} runs in {unit}, not a tmux pane, agent session or agentctl unit; left alone")));
    }
    if me == Some(unit.as_str()) {
        return Err((
            1,
            format!("agent-hold lower: pid {pid} is in this pane ({unit}); left alone"),
        ));
    }
    Ok(unit)
}

/// Lower each batch unit under `pid`. A claude started from a pane's shell runs in its own agent-*
/// scope (claude-acct scope), so the pane's pid alone left the session and all its work at full
/// weight: on 2026-11-29 the cpu hold's hand sessions had to be lowered by hand (ar-6765). A pane
/// running a build has hundreds of processes in a few cgroups, and this runs under load, so each
/// cgroup is resolved once. Whether every one was lowered.
fn lower_under(
    ctx: &Ctx,
    f: &Path,
    lowered: &mut String,
    pid: &str,
    me: Option<&str>,
) -> Result<bool, i32> {
    let mut ok = true;
    let mut seen = HashSet::new();
    for kid in descendants(&ctx.proc_root, pid) {
        let cg = std::fs::read(ctx.proc_root.join(&kid).join("cgroup")).unwrap_or_default();
        let cg = String::from_utf8_lossy(&cg);
        let cg = cg.split('\n').next().unwrap_or("").trim().to_string();
        if cg.is_empty() || !seen.insert(cg) {
            continue;
        }
        let Ok(unit) = unit_of(&ctx.proc_root, &kid) else {
            continue;
        };
        if !batch_unit(&unit) || me == Some(unit.as_str()) || in_list(&unit, lowered) {
            continue;
        }
        if !lower_unit(f, lowered, &unit, &format!("pid {kid}, under {pid}"))? {
            ok = false;
        }
    }
    Ok(ok)
}

pub(super) fn lower(ctx: &Ctx, args: &[String]) -> Run {
    let resource = args.first().map_or("", String::as_str);
    let pids = args.get(1..).unwrap_or(&[]);
    let f = lower_target(ctx, resource, pids)?;
    let mut lowered = field(&f, "lowered");
    let me = unit_of(&ctx.proc_root, "self").ok();
    let me = me.as_deref();
    let mut rc = 0;
    for pid in pids {
        let unit = match pid_unit(ctx, pid, me) {
            Ok(u) => u,
            Err((code, msg)) => {
                eprintln!("{msg}");
                rc = if code == 2 { 2 } else { rc.max(1) };
                continue;
            }
        };
        if in_list(&unit, &lowered) {
            println!("lowered: {unit} (pid {pid}, already)");
        } else if !lower_unit(&f, &mut lowered, &unit, &format!("pid {pid}"))? {
            rc = rc.max(1);
        }
        if !lower_under(ctx, &f, &mut lowered, pid, me)? {
            rc = rc.max(1);
        }
    }
    Ok(rc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pane_scope_is_batch_work() {
        for g in crate::wt::orphans::PANE_SCOPES {
            assert!(batch_unit(&g.replace('*', "1")), "{g}");
        }
        assert!(!batch_unit("foot.service"));
    }

    #[test]
    fn the_batch_unit_on_the_path_wins_over_an_inner_one() {
        let cg = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/tmux-spawn-1.scope/run-x.scope\n";
        assert_eq!(unit_in(cg, 1000).unwrap(), "tmux-spawn-1.scope");
        let cg = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/foot.service\n";
        assert_eq!(unit_in(cg, 1000).unwrap(), "foot.service");
        assert_eq!(
            unit_in("0::/system.slice/x.service", 1000),
            Err(NoUnit::NotUser)
        );
        assert_eq!(unit_in("", 1000), Err(NoUnit::Gone));
    }

    #[test]
    fn batch_units_are_panes_agent_scopes_and_agentctl_units() {
        for u in [
            "tmux-spawn-9.scope",
            "agent-x.scope",
            "agentctl@a.service",
            "agent-.scope",
        ] {
            assert!(batch_unit(u), "{u}");
        }
        for u in [
            "foot.service",
            "agent-x.service",
            "agentctl@a.scope",
            "agent.scope",
        ] {
            assert!(!batch_unit(u), "{u}");
        }
    }
}
