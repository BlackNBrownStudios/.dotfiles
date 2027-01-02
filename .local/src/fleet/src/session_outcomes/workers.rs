//! A native verb run on fleet workers over ssh, every worker at once so a sleeping laptop's ssh timeout
//! is not added up. `headless-rows` and the transcripts `run` reads elsewhere both go through it.

use super::TOOL;
use crate::ask::sys::with;
use crate::child::{run, Opt, Ran};
use crate::env_set;
use crate::hosts;

/// How long one worker's read may take; past it, what is unread waits for the next run.
const READ_SECS: &str = "300"; // mechanism: a guard on one worker's read

/// The workers to read, sorted. `SO_WORKERS` names a command that prints them, one a line. An error is
/// what the roster said when it failed or listed none, as it said it (often nothing).
pub fn roster() -> Result<Vec<String>, String> {
    let mut names: Vec<String> = match env_set("SO_WORKERS") {
        Some(cmd) => {
            let got = run(
                &with(&cmd, &[]),
                &Opt {
                    capture_err: true,
                    ..Opt::default()
                },
            );
            if !got.ok() || got.out.trim().is_empty() {
                return Err(got.err);
            }
            // a warning beside a roster that still read is only passed on
            eprint!("{}", got.err);
            got.out.lines().map(str::to_string).collect()
        }
        None => hosts::peers(&hosts::Cfg::from_env())?,
    };
    names.retain(|n| plain(n));
    names.sort();
    names.dedup();
    if names.is_empty() {
        return Err(String::new());
    }
    Ok(names)
}

/// A name fit to hand to ssh.
pub fn plain(name: &str) -> bool {
    let fits = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
    !name.is_empty() && name.chars().all(fits)
}

/// What each worker of `jobs` answered to `verb`, in their order. A job's text is the verb's stdin.
pub fn on_each(verb: &str, jobs: &[(String, Option<String>)]) -> Vec<Ran> {
    let runner = env_set("SO_WORKER_RUN").unwrap_or_else(|| "fleet-host-run".into());
    let read = |(host, stdin): &(String, Option<String>)| {
        let fed: &[(&str, &str)] = match stdin {
            Some(_) => &[("FLEET_SSH_STDIN", "1")],
            None => &[],
        };
        run(
            &with(&runner, &[host, "timeout", READ_SECS, TOOL, verb]),
            &Opt {
                stdin: stdin.as_deref(),
                capture_err: true,
                env: fed,
                ..Opt::default()
            },
        )
    };
    let read = &read;
    std::thread::scope(|s| {
        let jobs: Vec<_> = jobs.iter().map(|j| s.spawn(move || read(j))).collect();
        let done = jobs.into_iter().map(|j| j.join());
        done.map(|r| r.unwrap_or_else(|_| Ran::none(1))).collect()
    })
}
