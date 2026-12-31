//! user-units-failed - the probe behind the systemd-user-failed Sentinel watch.
//!
//!   user-units-failed [--exclude GLOB]... [--exclude-transient]
//!
//! Lists every systemd user unit in the failed state that no --exclude glob matches, one a line.
//! --exclude-transient also leaves out a transient unit (systemd Transient=yes, so systemd-run):
//! a named one such as ar-3634-backlog-dry-0140.service (exit 75, 2026-11-22) slips past the run-*
//! glob. Its failure is the job's caller's: fleet-triage triage resets a failed transient service and
//! files a failed transient scope as a fix(unit) row. A unit systemctl cannot show is listed, never dropped.
//! Exit 0 when none is left, 1 when one or more is. The exclude list is the watch's own (its
//! expect_cmd), one --exclude per unit class another signal owns, so every other unit is watched.
//! Until 2026-11-21 the watch matched only agentctl*, agent-*, fleet-*, sentinel* and watch-*, and
//! git-sync-notes.service failed about 191 times after the 11-20 crash with nothing paging (ar-4466).
//!
//! It was the bash program `.local/bin/user-units-failed`, and keeps its arguments, lines and exit
//! codes; systemctl runs by name through PATH.

use std::process::{Command, Stdio};

const ME: &str = "user-units-failed";

/// The check as `.local/bin/user-units-failed` runs it: `args` after the name, the exit code.
pub fn cli(args: &[String]) -> i32 {
    let (mut excludes, mut transient) = (Vec::new(), false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--exclude" => match it.next() {
                Some(g) => excludes.push(g.clone()),
                None => {
                    eprintln!("{ME}: --exclude needs a glob");
                    return 2;
                }
            },
            "--exclude-transient" => transient = true,
            other => {
                eprintln!("{ME}: unknown argument {other}");
                return 2;
            }
        }
    }
    let (rc, list) = both_streams(
        Command::new("systemctl").args("--user list-units --failed --no-legend --plain".split(' ')),
    );
    if rc != 0 {
        // The Sentinel companion reads an `unreadable:` line as "could not check", never as healthy.
        let last = list.rsplit('\n').next().unwrap_or("");
        crate::out_line(&format!(
            "unreadable: systemctl --user list-units failed: {last}"
        ));
        return 1;
    }
    let failed: Vec<String> = units(&list)
        .filter(|u| !excludes.iter().any(|g| fleet_base::ere::glob(g, u)))
        .filter(|u| !(transient && is_transient(u)))
        .map(str::to_string)
        .collect();
    if failed.is_empty() {
        return 0;
    }
    crate::core_cli::print_lines(failed);
    1
}

/// The first word of each line, as `while read -r unit _` splits it; blank lines give none.
fn units(list: &str) -> impl Iterator<Item = &str> {
    list.lines()
        .filter_map(|l| l.split([' ', '\t']).find(|w| !w.is_empty()))
}

/// `systemctl --user show -p Transient --value <unit>` says `yes`; any other answer, a failed call
/// included, keeps the unit listed.
fn is_transient(unit: &str) -> bool {
    let (_, out) = fleet_base::code_and_out(
        Command::new("systemctl")
            .args(["--user", "show", "-p", "Transient", "--value", unit])
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    );
    out.trim_end_matches('\n') == "yes"
}

/// `$(cmd 2>&1)`: the exit code and both streams in the order written, trailing newlines cut; a
/// command that cannot start is bash's 127 (or 126) with the error as its text.
fn both_streams(c: &mut Command) -> (i32, String) {
    let pipe = std::io::pipe().and_then(|(r, w)| Ok((r, w.try_clone()?, w)));
    let Ok((mut r, w2, w)) = pipe else {
        return (126, String::new());
    };
    c.stdin(Stdio::null()).stdout(w).stderr(w2);
    let child = fleet_base::spawn(c);
    // drop the parent's write ends, or the read below never ends
    c.stdout(Stdio::null()).stderr(Stdio::null());
    let mut child = match child {
        Ok(ch) => ch,
        Err(e) => return (crate::exec_rc(&e), format!("systemctl: {e}")),
    };
    let mut b = Vec::new();
    let _ = std::io::Read::read_to_end(&mut r, &mut b);
    let rc = child.wait().map(crate::rc_of).unwrap_or(1);
    let text = String::from_utf8_lossy(&b);
    (rc, text.trim_end_matches('\n').to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_line_gives_its_first_word_and_a_blank_line_none() {
        let list = "a.service loaded failed failed A\n\n  b.scope loaded failed\n\tc.path x";
        assert_eq!(
            units(list).collect::<Vec<_>>(),
            ["a.service", "b.scope", "c.path"]
        );
        assert_eq!(units("").count(), 0);
    }

    #[test]
    fn an_exclude_is_a_shell_glob() {
        assert!(fleet_base::ere::glob(
            "agentctl@*",
            "agentctl@tmp-gc.service"
        ));
        assert!(fleet_base::ere::glob("run-*", "run-r0123abcd.scope"));
        assert!(!fleet_base::ere::glob(
            "run-*",
            "ar-3634-backlog-dry-0140.service"
        ));
    }
}
