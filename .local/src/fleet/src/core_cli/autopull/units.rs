//! The systemd --user side of the steps: the manager reload, the wanted units a stow after boot left
//! inactive, the units whose file is back, and the restart of a running unit older than what it runs.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::{capped, quiet, secs, Ctx};

/// A guard on a hung user bus; `show '*'` measured 0.4s.
fn manager_secs() -> u64 {
    secs("DOTFILES_AUTOPULL_MANAGER_SECS", 30) // mechanism: a guard, not a budget
}

pub(super) fn has_systemctl() -> bool {
    crate::which("systemctl").is_some()
}

/// `systemctl --user <args>` under the manager guard: whether it exited 0, and its stdout.
fn systemctl(args: &[&str]) -> (bool, String) {
    let mut a = vec!["--user"];
    a.extend_from_slice(args);
    quiet(&mut capped(manager_secs(), "systemctl", &a))
}

/// `show` output, blank-line separated blocks of `Prop=value`, as one map per unit.
fn blocks(out: &str) -> Vec<HashMap<String, String>> {
    let mut v = Vec::new();
    let mut cur = HashMap::new();
    for l in out.lines() {
        if l.is_empty() {
            if !cur.is_empty() {
                v.push(std::mem::take(&mut cur));
            }
            continue;
        }
        if let Some((k, val)) = l.split_once('=') {
            cur.insert(k.to_string(), val.to_string());
        }
    }
    if !cur.is_empty() {
        v.push(cur);
    }
    v
}

fn get<'a>(b: &'a HashMap<String, String>, k: &str) -> &'a str {
    b.get(k).map_or("", String::as_str)
}

/// The deploy report linked a user unit or an environment.d file.
fn linked_unit(report: &str) -> bool {
    report.lines().any(|l| {
        l.strip_prefix("  linked ").is_some_and(|rest| {
            let p = rest.trim_start_matches(' ');
            p.starts_with("~/.config/systemd/user/") || p.starts_with("~/.config/environment.d/")
        })
    })
}

/// The loaded units whose file or drop-in changed since systemd read it: the first three, then
/// "and N more" (a template edit marks every instance); empty when none did.
fn stale_of(show: &str) -> String {
    let ids: Vec<String> = blocks(show)
        .iter()
        .filter(|b| get(b, "NeedDaemonReload") == "yes" && !get(b, "Id").is_empty())
        .map(|b| get(b, "Id").to_string())
        .collect();
    let mut out = ids.iter().take(3).cloned().collect::<Vec<_>>().join(" ");
    if ids.len() > 3 {
        out.push_str(&format!(" and {} more", ids.len() - 3));
    }
    out
}

/// One line when it reloaded systemd --user or failed to. It reloads when the deploy linked a user
/// unit or environment.d file (a file the pull added is linked after the merge hook's reload, so it
/// stayed unread until the next boot, ar-5878), or when a loaded unit's file changed since systemd
/// read it: the merge hook is the public checkout's alone, so a pulled edit to a private unit was
/// never loaded (ar-10034), and this heals a stale load whatever pulled it.
pub(super) fn manager(c: &Ctx, report: &str) {
    if !has_systemctl() {
        return;
    }
    let why = if linked_unit(report) {
        "linked a user unit or environment.d file".to_string()
    } else {
        let stale = stale_of(&systemctl(&["show", "*", "-p", "Id", "-p", "NeedDaemonReload"]).1);
        if stale.is_empty() {
            return;
        }
        format!("a loaded user unit changed on disk ({stale})")
    };
    if systemctl(&["daemon-reload"]).0 {
        c.announce(&format!("~: {why}, reloaded systemd --user"));
    } else {
        c.announce(&format!(
            "~: {why}, and systemctl --user daemon-reload failed; run it by hand"
        ));
    }
}

/// The user's runtime dir, as the bash libs name it: `$XDG_RUNTIME_DIR`, else `/run/user/<uid>` (cron and
/// ssh set none), so a writer and its reader always meet, never in a shared /tmp.
fn runtime_dir() -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    crate::env_set("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            let uid = std::fs::metadata("/proc/self").ok()?.uid();
            Some(PathBuf::from(format!("/run/user/{uid}")))
        })
}

/// One line per unit `.local/lib/gone-units.sh` stopped (an empty note file named after it in
/// `<runtime dir>/gone-units`) whose file is back, started now or failed to. A unit that moves between
/// the checkouts loses its file for a while, and systemd may still hold its old start time once it is
/// back, so nothing else would start it (ar-11101). The note goes either way, and for one already
/// running, so a later stop by hand holds.
pub(super) fn back_units(c: &Ctx) {
    let Some(dir) = runtime_dir().map(|d| d.join("gone-units")) else {
        return;
    };
    for note in super::entries(&dir, false) {
        let Some(unit) = note.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        if !c.home.join(".config/systemd/user").join(&unit).exists() {
            continue;
        }
        let _ = std::fs::remove_file(&note);
        if systemctl(&["is-active", "--quiet", &unit]).0 {
            continue;
        }
        if systemctl(&["start", &unit]).0 {
            c.announce(&format!("~: started {unit}, its unit file is back"));
        } else {
            c.announce(&format!(
                "~: {unit} has its unit file back and could not be started: systemctl --user start {unit}"
            ));
        }
    }
}

/// Why a planner restarts a unit, left for the unit's own stop hook (agent-web-exit): one line in
/// `$UNIT_STOP_REASON_DIR/<unit>`, default `<runtime dir>/unit-stop-reason`, the file
/// `.local/lib/unit-stop-reason.sh` writes for its bash planners. Never fails the restart.
fn note_stop_reason(unit: &str, reason: &str) {
    let dir = crate::env_set("UNIT_STOP_REASON_DIR")
        .map(PathBuf::from)
        .or_else(|| runtime_dir().map(|d| d.join("unit-stop-reason")));
    if let Some(dir) = dir {
        if std::fs::create_dir_all(&dir).is_ok() {
            let _ = std::fs::write(dir.join(unit), format!("{reason}\n"));
        }
    }
}

/// The wanted units never started since this user manager came up: loaded, inactive, never left
/// inactive, and never tried or whose start condition failed.
fn never_started(show: &str) -> Vec<String> {
    blocks(show)
        .iter()
        .filter(|p| {
            get(p, "LoadState") == "loaded"
                && get(p, "ActiveState") == "inactive"
                && get(p, "InactiveExitTimestampMonotonic") == "0"
                && (get(p, "ConditionTimestampMonotonic") == "0"
                    || get(p, "ConditionResult") == "no")
                && !get(p, "Id").is_empty()
        })
        .map(|p| get(p, "Id").to_string())
        .collect()
}

/// One line when it started a unit `target` wants or failed to. The stow enables a timer by a link in
/// timers.target.wants and a path unit by one in default.target.wants, but systemd starts a wanted
/// unit only when its target starts, at boot: one linked after that stays inactive until the next boot
/// (ctl-hel1's fleet-node-publish.timer, ar-10035; fleet-promote.path after #6298). The agent-store
/// timers wait on ~/.agent/.sync/peer and fleet-pulse on its token (ar-10533), so a machine that gets
/// them after boot is started here. A unit stopped on purpose had left inactive and stays stopped; a
/// start whose condition still fails is skipped again, quietly. Only units named `*<suffix>`.
pub(super) fn wanted(c: &Ctx, target: &str, suffix: &str) {
    if !has_systemctl() {
        return;
    }
    let dir = c.home.join(format!(".config/systemd/user/{target}.wants"));
    if !dir.is_dir() || !systemctl(&["is-active", "--quiet", target]).0 {
        return;
    }
    let units: Vec<String> = super::entries(&dir, true)
        .iter()
        .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .filter(|n| n.ends_with(suffix))
        .collect();
    if units.is_empty() {
        return;
    }
    let mut args = vec![
        "show",
        "-p",
        "Id",
        "-p",
        "LoadState",
        "-p",
        "ActiveState",
        "-p",
        "InactiveExitTimestampMonotonic",
        "-p",
        "ConditionTimestampMonotonic",
        "-p",
        "ConditionResult",
        "--",
    ];
    args.extend(units.iter().map(String::as_str));
    let todo = never_started(&systemctl(&args).1);
    if todo.is_empty() {
        return;
    }
    let names = todo.join(" ");
    let mut start = vec!["start", "--"];
    start.extend(todo.iter().map(String::as_str));
    if !systemctl(&start).0 {
        c.announce(&format!(
            "~: {names} wanted by {target} never started, and starting them failed: systemctl --user start {names}"
        ));
        return;
    }
    let mut show = vec!["show", "-p", "Id", "-p", "ActiveState", "--"];
    show.extend(todo.iter().map(String::as_str));
    let up: Vec<String> = blocks(&systemctl(&show).1)
        .iter()
        .filter(|b| !matches!(get(b, "ActiveState"), "inactive" | "") && !get(b, "Id").is_empty())
        .map(|b| get(b, "Id").to_string())
        .collect();
    if !up.is_empty() {
        c.announce(&format!(
            "~: started {}, wanted by {target} but not started since this user manager came up",
            up.join(" ")
        ));
    }
}

/// Whether `file` last changed after `started` (seconds since the epoch): a unit started before
/// then runs the old build.
fn built_after(file: &Path, started: u64) -> bool {
    std::fs::metadata(file)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .is_some_and(|d| d.as_secs() > started)
}

/// A running user `unit` that started before `file` last changed still runs the old `what`, so restart
/// it; one line when it restarted or failed; true only when it restarted the unit. The unit's
/// stop-reason file says why first, for its stop hook.
pub(super) fn restart_stale(c: &Ctx, unit: &str, file: &Path, what: &str) -> bool {
    if !has_systemctl() {
        return false;
    }
    let show = |p: &str, extra: &[&str]| {
        let mut a = vec!["--user", "show", unit, "-p", p, "--value"];
        a.extend_from_slice(extra);
        let mut cmd = Command::new("systemctl");
        cmd.args(&a);
        quiet(&mut cmd).1.trim().to_string()
    };
    if show("ActiveState", &[]) != "active" {
        return false;
    }
    let started = show("ActiveEnterTimestamp", &["--timestamp=unix"]);
    let Ok(started) = started.trim_start_matches('@').parse::<u64>() else {
        return false;
    };
    if !built_after(file, started) {
        return false;
    }
    note_stop_reason(unit, &format!("autopull: new {what}"));
    let mut cmd = Command::new("systemctl");
    cmd.args(["--user", "restart", unit]);
    if quiet(&mut cmd).0 {
        c.announce(&format!("~: restarted {unit} on the new {what}"));
        true
    } else {
        c.announce(&format!(
            "~: {unit} runs an old {what} and its restart failed: systemctl --user restart {unit}"
        ));
        false
    }
}

/// The last `KEY=` value of a runner conf, read as text as `source` would leave it.
fn last_value<'a>(conf: &'a str, key: &str) -> Option<&'a str> {
    conf.lines().filter_map(|l| l.strip_prefix(key)).next_back()
}

/// A conf whose last KIND is persistent: `persistent`, quoted or not, then a space or the end.
fn persistent(conf: &str) -> bool {
    let Some(k) = last_value(conf, "KIND=") else {
        return false;
    };
    let k = k.strip_prefix(['"', '\'']).unwrap_or(k);
    let Some(rest) = k.strip_prefix("persistent") else {
        return false;
    };
    let rest = rest.strip_prefix(['"', '\'']).unwrap_or(rest);
    rest.is_empty() || rest.starts_with(char::is_whitespace)
}

/// The script a conf's last COMMAND runs: its first word, `$HOME` or `${HOME}` expanded after the
/// cut, so a home with a space in it stays one path.
fn command_script(conf: &str, home: &str) -> Option<String> {
    let cmd = last_value(conf, "COMMAND=")?;
    let cmd = cmd.strip_prefix(['"', '\'']).unwrap_or(cmd);
    let word = cmd.split([' ', '"', '\'']).next().unwrap_or("");
    let word = if let Some(r) = word.strip_prefix("${HOME}") {
        format!("{home}{r}")
    } else if let Some(r) = word.strip_prefix("$HOME") {
        format!("{home}{r}")
    } else {
        word.to_string()
    };
    Some(word)
}

/// One line per persistent agentctl runner it restarted. A KIND=persistent conf's unit is
/// agentctl@<name>.service and the first word of its COMMAND is the script it runs; a pull that
/// changes that script leaves the running process on the old functions (the route prompt of #1815
/// filed with the old one for hours, ar-1633). One that is not running stays down. Only the script
/// itself is compared: a lib it sources reaches a runner that checks its own files at its next pass,
/// and any other at its next start.
pub(super) fn runners(c: &Ctx) {
    let dir = crate::env_set("AGENTCTL_CONF_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| c.home.join(".config/agentctl/agents"));
    let home = c.home.to_string_lossy().into_owned();
    for conf in super::entries(&dir, false) {
        let Some(name) = conf
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_suffix(".conf"))
        else {
            continue;
        };
        let Ok(text) = std::fs::read_to_string(&conf) else {
            continue;
        };
        if !conf.is_file() || !persistent(&text) {
            continue;
        }
        let Some(cmd) = command_script(&text, &home) else {
            continue;
        };
        let Ok(script) = std::fs::canonicalize(&cmd) else {
            continue;
        };
        if !script.is_file() {
            continue;
        }
        let what = script
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        restart_stale(c, &format!("agentctl@{name}.service"), &script, &what);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_names_three_then_counts_the_rest_in_any_property_order() {
        let show = "Id=a.service\nNeedDaemonReload=yes\n\nNeedDaemonReload=no\nId=b.service\n\nNeedDaemonReload=yes\nId=c.service\n\nId=d.service\nNeedDaemonReload=yes\n\nId=e.service\nNeedDaemonReload=yes\n";
        assert_eq!(stale_of(show), "a.service c.service d.service and 1 more");
        assert_eq!(stale_of("Id=x\nNeedDaemonReload=no\n"), "");
    }

    #[test]
    fn a_linked_unit_or_environment_file_is_read_from_the_report() {
        assert!(linked_unit("  linked   ~/.config/systemd/user/x.timer\n"));
        assert!(linked_unit("  linked ~/.config/environment.d/10-x.conf"));
        assert!(!linked_unit("  linked ~/.config/hypr/x.conf"));
        assert!(!linked_unit("linked ~/.config/systemd/user/x.timer"));
    }

    #[test]
    fn a_unit_never_started_is_loaded_inactive_and_untried_or_condition_failed() {
        let show = "Id=a.timer\nLoadState=loaded\nActiveState=inactive\nInactiveExitTimestampMonotonic=0\nConditionTimestampMonotonic=0\nConditionResult=yes\n\n\
Id=b.timer\nLoadState=loaded\nActiveState=inactive\nInactiveExitTimestampMonotonic=0\nConditionTimestampMonotonic=5\nConditionResult=no\n\n\
Id=c.timer\nLoadState=loaded\nActiveState=inactive\nInactiveExitTimestampMonotonic=9\nConditionTimestampMonotonic=0\nConditionResult=yes\n\n\
Id=d.timer\nLoadState=loaded\nActiveState=active\nInactiveExitTimestampMonotonic=0\nConditionTimestampMonotonic=0\n";
        assert_eq!(never_started(show), vec!["a.timer", "b.timer"]);
    }

    #[test]
    fn a_runner_conf_reads_its_last_kind_and_command() {
        let conf = "KIND=oneshot\nKIND=\"persistent\"\nCOMMAND=\"$HOME/bin/run x\"\n";
        assert!(persistent(conf));
        assert!(persistent("KIND=persistent # always on\n"));
        assert!(!persistent("KIND=persistent2\n"));
        assert!(!persistent("KIND=persistent\nKIND=timer\n"));
        assert!(!persistent("COMMAND=x\n"));
        assert_eq!(command_script(conf, "/h o"), Some("/h o/bin/run".into()));
        assert_eq!(
            command_script("COMMAND='${HOME}/a' b", "/h"),
            Some("/h/a".into())
        );
        assert_eq!(
            command_script("COMMAND=/abs/s --flag", "/h"),
            Some("/abs/s".into())
        );
    }
}
