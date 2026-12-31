//! `fleet-node drill failover|lease-page`: the two live drills of the fleet lease the human runs
//! (docs/operations/fleet-failover.md). `failover` proves another peer can hold the fleet lease and
//! pins it back; `lease-page` proves the holder-down page fires and clears on a scratch lease. Each
//! was a bash program of its own (`fleet-failover-drill`, `fleet-lease-page-drill`).

mod failover;
mod lease_page;

use super::Ctx;
use std::time::Duration;

pub(super) const USAGE: &str = "usage: fleet-node drill failover [--taker HOST] [--dry-run] | drill lease-page [--lease NAME] [--dry-run]";

/// `fleet-node drill <which> ...`'s exit code.
pub(super) fn run(c: &Ctx, args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("failover") => failover::run(c, &args[1..]),
        Some("lease-page") => lease_page::run(c, &args[1..]),
        Some("-h" | "--help") => {
            println!("{USAGE}");
            0
        }
        _ => {
            eprintln!("{USAGE}");
            2
        }
    }
}

/// say.sh's `say`: one line on stdout, `==> ` under SAY_COLOR=1, `<prefix>: ` on stderr under
/// SAY_PREFIX, nothing under SAY_QUIET=1.
fn say(msg: &str) {
    if fleet_base::var("SAY_QUIET") == "1" {
        return;
    }
    let prefix = fleet_base::var("SAY_PREFIX");
    if fleet_base::var("SAY_COLOR") == "1" {
        crate::text::say(format!("\x1b[1;36m==>\x1b[0m {msg}\n"));
    } else if !prefix.is_empty() {
        eprintln!("{prefix}: {msg}");
    } else {
        crate::text::say(format!("{msg}\n"));
    }
}

/// A whole-seconds knob from the environment, `default` when unset or not a number.
fn secs(name: &str, default: i64) -> i64 {
    crate::env_i64(name, default)
}

/// Sleep `s` seconds; none for zero or less.
fn sleep_s(s: i64) {
    if s > 0 {
        std::thread::sleep(Duration::from_secs(s.unsigned_abs()));
    }
}

/// fleet-kubeconfig.sh's `fleet_kubeconfig`: the scoped kubeconfig when readable, else the default.
fn kubeconfig(c: &Ctx) -> String {
    let scoped = crate::var_or(
        "FLEET_KUBECONFIG_SCOPED",
        &c.under_home(".config/schedules-sync/kubeconfig"),
    );
    if std::fs::File::open(&scoped).is_ok() {
        scoped
    } else {
        crate::var_or("KUBECONFIG", &c.under_home(".kube/config"))
    }
}

/// A drill's flags: `<value_flag> V` and `--dry-run`. Err is the exit code: 0 after `--help`, 2 on a
/// usage error.
fn flags(
    args: &[String],
    value_flag: &str,
    help: &str,
    usage: &str,
) -> Result<(Option<String>, bool), i32> {
    let (mut val, mut dry, mut it) = (None, false, args.iter());
    while let Some(a) = it.next() {
        match (a.as_str(), it.as_slice().first()) {
            ("--dry-run", _) => dry = true,
            ("-h" | "--help", _) => {
                print!("{help}");
                return Err(0);
            }
            (f, Some(v)) if f == value_flag => {
                val = Some(v.clone());
                it.next();
            }
            _ => {
                eprintln!("{usage}");
                return Err(2);
            }
        }
    }
    Ok((val, dry))
}

/// The text, `nothing` when it is empty, for a FAIL line.
fn or_nothing(s: &str) -> &str {
    if s.is_empty() {
        "nothing"
    } else {
        s
    }
}

/// What a `$(cmd)` substitution keeps: the text, trailing newlines cut.
fn chomp(s: &str) -> String {
    s.trim_end_matches('\n').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chomp_cuts_only_trailing_newlines() {
        assert_eq!(chomp("a b\n\n"), "a b");
        assert_eq!(chomp("\na"), "\na");
    }
}
