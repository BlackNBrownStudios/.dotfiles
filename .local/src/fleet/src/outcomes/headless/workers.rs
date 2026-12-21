//! Each fleet worker's headless rows, read over ssh (`headless-rows` there), every worker at once so a
//! sleeping laptop's ssh timeout is not added up. A run fleet-dispatch placed on a worker left its
//! record in that worker's own stores, so read here alone it got no line, and so no outcome (ar-3182).
//! A worker that does not answer, or an older one without the verb, is a note and no lines; a session
//! never seen is always due, so the next run that reads that worker writes them.

use super::{brief, note};
use crate::ask::sys::{run, with, Opt, Ran};
use crate::dispatch::sys::var;
use crate::hosts;
use crate::json::{self, Value};
use crate::outcomes::{NAME, TOOL};

/// How long one worker's read may take; past it, what is unread waits for the next run.
const READ_SECS: &str = "300"; // bounded: SO_WORKER_SECS sets it

/// Every worker's rows, by worker name, and a note for what one could not read.
pub fn rows(notes: &mut Vec<String>) -> Vec<Value> {
    let names = roster(notes);
    let runner = var("SO_WORKER_RUN").unwrap_or_else(|| "fleet-host-run".into());
    let secs = var("SO_WORKER_SECS").unwrap_or_else(|| READ_SECS.into());
    let read = |name: &str| {
        let words = with(&runner, &[name, "timeout", &secs, TOOL, "headless-rows"]);
        run(
            &words,
            &Opt {
                capture_err: true,
                ..Opt::default()
            },
        )
    };
    let read = &read;
    let answers: Vec<Ran> = std::thread::scope(|s| {
        let jobs: Vec<_> = names.iter().map(|n| s.spawn(move || read(n))).collect();
        let done = jobs.into_iter().map(|j| j.join());
        done.map(|r| r.unwrap_or_else(|_| Ran::none(1))).collect()
    });
    let mut out = Vec::new();
    for (w, got) in names.iter().zip(&answers) {
        if !got.ok() {
            let why = brief(&got.err);
            note(notes, format!("{w} rows unread (rc {}): {why}", got.code));
            continue;
        }
        out.extend(json::values(&got.out));
        let said = got.err.lines();
        for l in said.filter_map(|l| l.strip_prefix(NAME)?.strip_prefix(": ")) {
            note(notes, format!("{w}: {l}"));
        }
    }
    out
}

/// The workers to read, sorted. A roster that cannot be read lists none, which is a note: every run
/// placed on one would go unread. `SO_WORKERS` names a command that prints them, one a line.
fn roster(notes: &mut Vec<String>) -> Vec<String> {
    let mut names: Vec<String> = match var("SO_WORKERS") {
        Some(cmd) => {
            let got = run(
                &with(&cmd, &[]),
                &Opt {
                    capture_err: true,
                    ..Opt::default()
                },
            );
            let none = !got.ok() || got.out.trim().is_empty();
            if none && !got.err.trim().is_empty() {
                note(notes, format!("fleet workers unread: {}", brief(&got.err)));
            } else {
                // a warning beside a roster that still read is only passed on
                eprint!("{}", got.err);
            }
            got.out.lines().map(str::to_string).collect()
        }
        None => {
            let cfg = hosts::Cfg::from_env();
            let me = hosts::this_host();
            let all = match hosts::text(&cfg) {
                Some(t) => hosts::parse(&t, &cfg.group),
                // no roster to read on a machine with no home-config
                None if cfg.inventory.is_none() && hosts::inventory_repo().is_none() => Ok(vec![]),
                None => Err("the fleet roster does not read".to_string()),
            };
            let all = all.unwrap_or_else(|e| {
                note(notes, format!("fleet workers unread: {}", brief(&e)));
                vec![]
            });
            let names = all.iter().map(|h| h.at("name").text());
            names.filter(|n| *n != me).collect()
        }
    };
    let plain = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
    names.retain(|n| !n.is_empty() && n.chars().all(plain));
    names.sort();
    names.dedup();
    names
}
