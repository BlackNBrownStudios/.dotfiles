//! Groups: one name of `.config/agent-hold/groups.conf` that sets, releases and shows several
//! resources, then syncs every machine of the roster and prints what each reads (kblab fleet hold,
//! release and show). A pause of the whole fleet was up to 12 hand-typed calls over ssh: a write is
//! pushed at once, but an idle machine pulls it only on its store-sync timer, 15 minutes at most, and
//! nothing said which had read it (2026-12-28).

use super::{expired, field, hold_root, release, write, Ctx};
use crate::hosts;
use crate::kept::Tool;
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// mechanism: the bound the other callers of a whole-store `fresh` put on it (WORKER_PULL_SECS), whose own
/// lock wait is half of it. Past it the machine is read as it stands, and its own timer still brings the change.
const GROUP_SYNC_SECS: &str = "60";

/// What a peer runs: a sync first when asked, then its `agent-hold list`.
const PEER_SCRIPT: &str =
    r#"[ "$1" != sync ] || timeout "$2" store-sync fresh >/dev/null 2>&1; agent-hold list"#;

/// The group verb run in this process with its output kept, so a failure says all of it on stderr.
const GROUP: Tool = Tool::new("agent-hold", main);

/// AGENT_HOLD_GROUPS, else the checkout's `.config/agent-hold/groups.conf`.
fn conf() -> Option<PathBuf> {
    match std::env::var("AGENT_HOLD_GROUPS") {
        Ok(p) if !p.is_empty() => Some(PathBuf::from(p)),
        _ => fleet_base::checkout::local()
            .ok()?
            .parent()
            .map(|c| c.join(".config/agent-hold/groups.conf")),
    }
}

/// The resources of group `name`, none for a name that is no group.
fn members(name: &str) -> Vec<String> {
    let text = conf()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default();
    members_in(&text, name)
}

/// The resources on every `name:` line of `text`, in order (the bash's `sed -n "s/^name: *//p"`).
fn members_in(text: &str, name: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| l.strip_prefix(name)?.strip_prefix(':'))
        .flat_map(str::split_whitespace)
        .map(str::to_string)
        .collect()
}

/// The group a `set|release|show <name>` call names, if it names one.
pub(super) fn of(verb: &str, rest: &[String]) -> Option<String> {
    let name = rest.first()?;
    let lower = !name.is_empty() && name.bytes().all(|b| b.is_ascii_lowercase());
    (matches!(verb, "set" | "release" | "show") && lower && !members(name).is_empty())
        .then(|| name.clone())
}

/// Run the group verb; its whole output goes to stdout on success, else to stderr, since kblab and the
/// Flow tab show a failure's stderr and one stdout line of a success.
pub(super) fn run(verb: &str, group: &str, rest: &[String]) -> i32 {
    let mut args = vec![verb, group];
    args.extend(rest.iter().map(String::as_str));
    let ran = GROUP.call(&args).run_both();
    if ran.rc == 0 {
        print!("{}", ran.out);
    } else {
        eprint!("{}", ran.out);
    }
    ran.rc
}

/// `<verb> <group> [args...]`: the verb over each member, then the report.
fn main(args: &[String]) -> i32 {
    let (verb, group, rest) = (args[0].as_str(), args[1].as_str(), &args[2..]);
    let root = match hold_root() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    let ctx = Ctx::new(root, group.to_string());
    let members = members(group);
    let mut rc = 0;
    // A hold set elsewhere up to a timer ago is not here yet: without this a release says released and leaves it.
    if !store_fresh() {
        rc = 1;
        eprintln!("agent-hold: this machine could not read the newest holds first, so one set elsewhere may be missing here");
    }
    if !each(&ctx, verb, &members, rest) {
        rc = 1;
    }
    if verb == "show" {
        return if report(&ctx, &members, "read") {
            rc
        } else {
            1
        };
    }
    if !sync() || !report(&ctx, &members, "sync") {
        rc = 1;
    }
    if verb == "release" && !resume_answers() {
        rc = 1;
    }
    rc
}

/// The verb over each member; false when one refused.
fn each(ctx: &Ctx, verb: &str, members: &[String], rest: &[String]) -> bool {
    let mut ok = true;
    for r in members {
        let f = ctx.file(r);
        let mut a = vec![r.clone()];
        a.extend(rest.iter().cloned());
        match verb {
            "set" => {
                // The human's own standing hold stays as it is: a re-set would drop its grants. One with an
                // end is set again, or that stage would start by itself while the rest stay held.
                if f.is_file() && field(&f, "by") == "human" && field(&f, "until").is_empty() {
                    println!("already held: {r}");
                    continue;
                }
                if write::set(ctx, &a) != Ok(0) {
                    ok = false;
                }
            }
            "release" => {
                if !f.is_file() {
                    continue;
                }
                if field(&f, "by") != "human" && !expired(&f) {
                    println!(
                        "kept: {r}, held by {}: {} (kblab hold release {r})",
                        field(&f, "by"),
                        field(&f, "reason")
                    );
                    continue;
                }
                if release::release(ctx, &a, false) != Ok(0) {
                    ok = false;
                }
            }
            _ => {}
        }
    }
    ok
}

/// The members held in `list`, `agent-hold list` lines, sorted and space-separated.
fn held_in(list: &str, members: &[String]) -> String {
    let mut held: Vec<&str> = list
        .lines()
        .filter_map(|l| l.split('\t').next())
        .filter(|r| members.iter().any(|m| m == r))
        .collect();
    held.sort_unstable();
    held.dedup();
    held.join(" ")
}

/// What a machine reads of the group, as its report line says it.
fn word(held: &str) -> String {
    if held.is_empty() {
        "released".to_string()
    } else {
        format!("held: {held}")
    }
}

/// One line per machine, what it reads of the group; false when one did not answer or reads other than
/// this machine does.
fn report(ctx: &Ctx, members: &[String], how: &str) -> bool {
    let here: String = ctx
        .holds()
        .iter()
        .filter(|f| !expired(f))
        .map(|f| format!("{}\t\n", super::name_of(f)))
        .collect();
    let want = held_in(&here, members);
    println!("{:<20} {}", hosts::this_host(), word(&want));
    let peers = match hosts::peers(&hosts::Cfg::from_env()) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("agent-hold: {e}, so no other machine was asked");
            return false;
        }
    };
    // A roster that names nobody would call a pause confirmed that nobody confirmed.
    if peers.is_empty() {
        eprintln!("agent-hold: the roster names no other machine, so none was asked");
        return false;
    }
    let answers = ask_peers(&peers, how);
    let mut ok = true;
    for (p, got) in peers.iter().zip(answers) {
        let Some(list) = got else {
            println!(
                "{p:<20} no answer; it reads the change on its next sync, within 15 minutes of being up"
            );
            ok = false;
            continue;
        };
        let got = held_in(&list, members);
        if got == want {
            println!("{p:<20} {}", word(&got));
        } else {
            println!(
                "{p:<20} {} (behind; it catches up on its next sync)",
                word(&got)
            );
            ok = false;
        }
    }
    ok
}

/// Each peer's `agent-hold list`, after a sync there when HOW is sync, asked all at once; None for one
/// that did not answer.
fn ask_peers(peers: &[String], how: &str) -> Vec<Option<String>> {
    let bin = hosts::host_run();
    std::thread::scope(|s| {
        let calls: Vec<_> = peers
            .iter()
            .map(|p| {
                let bin = &bin;
                s.spawn(move || {
                    let out = fleet_base::output(
                        Command::new(bin)
                            .args([
                                p,
                                "bash",
                                "-c",
                                PEER_SCRIPT,
                                "group-host",
                                how,
                                GROUP_SYNC_SECS,
                            ])
                            .stdin(Stdio::null())
                            .stderr(Stdio::null()),
                    );
                    out.ok()
                        .filter(|o| o.status.success())
                        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                })
            })
            .collect();
        calls.into_iter().map(|c| c.join().ok().flatten()).collect()
    })
}

/// Push this machine's holds now, so the machines asked next can pull them.
fn sync() -> bool {
    let pushed = fleet_base::status(
        Command::new("store-sync")
            .arg("--now")
            .env("AGENT_STORE_HOOK", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    )
    .is_ok_and(|s| s.success());
    if !pushed {
        eprintln!("agent-hold: the change is written here but store-sync did not push it (store-sync --now says why)");
    }
    pushed
}

/// Bring the other machines' holds and answers here; false when origin's tip could not be read.
pub(super) fn store_fresh() -> bool {
    fleet_base::status(
        Command::new("timeout")
            .args([GROUP_SYNC_SECS, "store-sync", "fresh"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    )
    .is_ok_and(|s| s.success())
}

/// Start what a dispatch or runners hold kept back, the answers given while held (`ask-resume --all`).
pub(super) fn resume_answers() -> bool {
    let resumed = fleet_base::status(Command::new("ask-resume").arg("--all").stdin(Stdio::null()))
        .is_ok_and(|s| s.success());
    if !resumed {
        eprintln!("agent-hold: the release stands, but an answer given while held did not resume (above); ask-resume --all tries it again");
    }
    resumed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn members_in_reads_every_line_of_the_group() {
        let conf = "# fleet: not a line\nfleet: dispatch runners\nland: land\nfleet: promote\n";
        assert_eq!(
            members_in(conf, "fleet"),
            w(&["dispatch", "runners", "promote"])
        );
        // NEGATIVE CONTROL: a name that is no group has no members
        assert!(members_in(conf, "nope").is_empty());
    }

    #[test]
    fn held_in_keeps_the_members_sorted_once() {
        let list = "runners\tt\tby\tr\nland\tt\tby\tr\ndispatch\tt\tby\tr\n";
        assert_eq!(
            held_in(list, &w(&["dispatch", "runners", "promote"])),
            "dispatch runners"
        );
        // NEGATIVE CONTROL: no member held reads as nothing
        assert_eq!(held_in("land\tt\tby\tr\n", &w(&["dispatch"])), "");
    }
}
