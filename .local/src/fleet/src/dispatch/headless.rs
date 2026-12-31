//! headless_land: a green parked PR is landed by agent-land with no lander session: 21 lander sessions on
//! 15 items (47 USD in 7 days to 2026-12-11) only ran agent-land on a PR already green (ar-9032, ar-9102).
//! agent-land starts as the transient user service fleet-land-<slug>, the item is stamped `headless_land:
//! <head> <host>`, and this answers at once: its gates and checks run past any reap's lock (#5698 ran it
//! inline and closed). agent-land moves the item to done itself, or parks it on
//! its validate item.
//!
//! Its `fleet-dispatch store` op (cli.rs routes each call to this table):
//! headless-land [--held WHY [--remote 1]] -- SLUG PR HEAD < item   prints what it did; exit 0 taken, 1 a lander session takes it

use super::key_text;
use super::marks::set;
use super::mergeask::short;
use super::op::{item, text_out, Ops};
use super::sys::{forge_pr, is_repo_ref, logline, pr_dir, split_ref};
use super::validate::plan_land_args;
use crate::ask::sys::{run, Opt};
use fleet_base::json::Value;

pub(crate) const OPS: &Ops = &[("headless-land", &["--held", "--remote"], 3, |c| {
    let held = Held {
        why: c.flag("--held").unwrap_or(""),
        remote: c.flag("--remote") == Some("1"),
    };
    let (slug, pr, head) = (
        c.word(0, "the item's slug")?,
        c.word(1, "the PR")?,
        c.word(2, "the head")?,
    );
    Ok(match headless_land(slug, &item(c)?, pr, head, &held) {
        Land::Taken(l) => text_out(&l.unwrap_or_default()),
        Land::Not => 1,
    })
})];

/// The start gate the bash side read (land_gate in lib/adopt.sh): a start is gated as a session's is, none
/// under the dispatch hold or a runners hold, or this machine's own load (`why`, empty for none); under
/// the load with a fleet worker open (`remote`), a lander placed there lands it now instead.
pub(super) struct Held<'a> {
    pub(super) why: &'a str,
    pub(super) remote: bool,
}

/// What headless_land did: Taken, the PR is landing or waits for its headless start (what it says, if
/// anything); Not, a lander session takes it.
pub(super) enum Land {
    Taken(Option<String>),
    Not,
}

/// One GitHub-shaped ref and no split item. A two-PR item's pr is `o/r#N o2/r2#M`, which is_repo_ref reads as one ref.
fn one_repo_ref(pr: &str, it: &Value) -> bool {
    let split = key_text(it, "partial") + &key_text(it, "later_prs");
    is_repo_ref(pr) && !pr.contains(char::is_whitespace) && split.is_empty()
}

/// A PR a headless agent-land can take: one GitHub ref of an item that is not split. As pr_fj: ref-forge exits 0 for a
/// Forgejo PR, 1 and 2 for GitHub's, past 2 for a forge it cannot read (never read as GitHub).
pub(super) fn takes(pr: &str, it: &Value) -> bool {
    let project = key_text(it, "project");
    one_repo_ref(pr, it)
        && matches!(
            forge_pr(&["ref-forge", pr, &pr_dir(pr, &project)], false).code,
            1 | 2
        )
}

/// headless_land: while the unit is active on this host, a later reap takes it here, so no lander starts
/// on the PR it lands, even once its head moves (agent-land merging its base up). The unit gone with the
/// stamp on this head (it ended without landing), or stamped on another host, which this host cannot read:
/// Not, said in the log, and the lander requeue runs, so one headless try per head and no time limit. Also
/// Not, with no start, for a Forgejo PR, a bare number, a multi-ref pr or a split item (agent-land clones only GitHub; a
/// split item's final landing is settle_partial's), a forge it cannot read, and when the stamp or the
/// unit's start fails. The stamp goes first, so a started unit always has one. Held, it is Taken and says
/// why in the log: the PR stays parked with no lander, and the next pass or green wake asks again. Under
/// this machine's load with a worker open, Not with no stamp. settle_item also calls it for a handed-off
/// item whose PR merged, and start_merged for a queued one, `head` its merge commit: agent-land then only records,
/// and it waits out the load.
pub(super) fn headless_land(slug: &str, it: &Value, pr: &str, head: &str, held: &Held) -> Land {
    if !takes(pr, it) {
        return Land::Not;
    }
    let unit = format!("fleet-land-{slug}");
    let host = crate::hosts::short_name();
    let stamp = key_text(it, "headless_land");
    let h = short(head);
    // The unit, not the stamp, says it runs: a stamp write that failed after the start leaves no stamp on a live unit.
    let active = run(
        &["systemctl", "--user", "is-active", "--quiet", &unit],
        &Opt::silent(),
    );
    if active.ok() {
        return Land::Taken(None);
    }
    let mut words = stamp.split(' ');
    let at = words.next().unwrap_or("");
    let on = words.next().unwrap_or(at);
    if at == head {
        ended(slug, pr, h, &unit, on);
        // A stamp with no host word names no other host, so it reads as this one's.
        let here = on == host || !stamp.contains(' ');
        stopped(slug, it, if here { "ended" } else { "elsewhere" }, h);
        return Land::Not;
    }
    if !held.why.is_empty() {
        return held_back(slug, it, pr, h, held);
    }
    if !set(
        slug,
        &[
            &format!("headless_land={head} {host}"),
            &format!("note=PR {pr} green at {h}; landing headless (unit {unit} on {host})"),
        ],
    ) {
        logline(&format!("queue item {slug}: headless agent-land of PR {pr} at {h} not started: its headless_land stamp did not write, so a lander session takes it"));
        stopped(slug, it, "stamp", h);
        return Land::Not;
    }
    if !dispatch_land(&unit, pr, slug, it) {
        logline(&format!("queue item {slug}: headless agent-land of PR {pr} at {h} did not start (systemd-run --user --unit {unit}), so a lander session takes it"));
        stopped(slug, it, "start", h);
        return Land::Not;
    }
    logline(&format!("queue item {slug}: PR {pr} green at {h}, landing headless by agent-land in unit {unit}, no lander session"));
    Land::Taken(Some(format!(
        "landing queue item {slug} headless (PR {pr} green at {h}, unit {unit})"
    )))
}

/// A stamp for this head with no unit running: the run ended without landing it, or runs on the host the
/// stamp names; its unit's last journal line goes in the log, and a lander session takes it (its land_stop
/// says which: ended here, or elsewhere).
fn ended(slug: &str, pr: &str, h: &str, unit: &str, on: &str) {
    let last = run(
        &[
            "journalctl",
            "--user",
            "-u",
            unit,
            "-n",
            "1",
            "-o",
            "cat",
            "--no-pager",
        ],
        &Opt::quiet(),
    );
    let last = last.out.lines().last().unwrap_or("");
    logline(&format!("queue item {slug}: headless agent-land of PR {pr} at {h} (unit {unit} on {on}) ended without landing it, or runs on that host where this reap cannot see it ({last}); a lander session takes it"));
}

/// Why the session-free landing stopped, on the item as `land_stop: <stop> <head>` (LAND_STOPS,
/// lib/end-reasons.conf), so the lander start it hands to reads by its cause (ar-12393). A write that fails is
/// said in the log; the lander still takes it. One already recorded is not written again on the next reap pass.
fn stopped(slug: &str, it: &Value, stop: &str, h: &str) {
    let v = format!("{stop} {h}");
    if it.at("land_stop").as_str() == Some(v.as_str()) {
        return;
    }
    if !set(slug, &[&format!("land_stop={v}")]) {
        logline(&format!(
            "queue item {slug}: its land_stop ({stop} {h}) did not write"
        ));
    }
}

/// The start gate holds it: under this machine's load with a worker open (and not yet merged) a lander
/// takes it there (Not); else it waits with no lander (Taken), the gate's reason in the log.
fn held_back(slug: &str, it: &Value, pr: &str, h: &str, held: &Held) -> Land {
    if held.remote && key_text(it, "merged").is_empty() {
        logline(&format!("queue item {slug}: PR {pr} green at {h} goes to a lander on an open worker, not headless here: {}", held.why));
        return Land::Not;
    }
    let why = held.why.strip_prefix("held: ").unwrap_or(held.why);
    logline(&format!("queue item {slug}: PR {pr} green at {h} waits for its headless agent-land, no lander: {why}"));
    Land::Taken(None)
}

/// dispatch's one call into agent-land, a ratcheted edge between two actors
/// (.config/shape-grow/coupling.conf): the transient user service `unit`, which returns once it started,
/// so it outlives the pass's oneshot unit, which kills its cgroup at exit. It runs from /, so agent-land
/// works from the mapped clone, with this PATH and none of the caller's session variables, so a pass run
/// by hand from a session claims nothing for it.
fn dispatch_land(unit: &str, pr: &str, slug: &str, it: &Value) -> bool {
    let (repo, n) = split_ref(pr);
    let path = format!(
        "--setenv=PATH={}",
        std::env::var("PATH").unwrap_or_default()
    );
    let plan = plan_words(&land_args(it));
    let mut w = vec![
        "systemd-run",
        "--user",
        "--unit",
        unit,
        "--collect",
        "--quiet",
        "-p",
        "WorkingDirectory=/",
        &path,
        "--",
        "agent-land",
        n,
        "--repo",
        repo,
        "--item",
        slug,
    ];
    w.extend(plan.iter().map(String::as_str));
    run(&w, &Opt::silent()).ok()
}

/// The plan and phase the recording run ticks: the item's own, else what its landing was given (`land_flags:`, agent-land
/// run/handoff.rs), for a phase no item field names.
fn land_args(it: &Value) -> String {
    let own = plan_land_args(it);
    if own.is_empty() {
        key_text(it, "land_flags")
    } else {
        own
    }
}

/// plan_land_args' shell words (` --plan F --phase 'line'`, a `'` written `'\''`) split as the shell
/// reads them.
fn plan_words(args: &str) -> Vec<String> {
    let (mut out, mut cur, mut quoted, mut any) = (vec![], String::new(), false, false);
    let mut chars = args.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\'' => {
                quoted = !quoted;
                any = true;
            }
            '\\' if !quoted => {
                if let Some(next) = chars.next() {
                    cur.push(next);
                    any = true;
                }
            }
            c if c.is_whitespace() && !quoted => {
                if any {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => {
                cur.push(c);
                any = true;
            }
        }
    }
    if any {
        out.push(cur);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{land_args, one_repo_ref, plan_words};
    use fleet_base::json::Value;

    #[test]
    fn a_multi_ref_pr_is_not_one_repo_ref() {
        let it = Value::obj(vec![]);
        assert!(one_repo_ref("o/r#1", &it));
        assert!(!one_repo_ref("o/r#1 o2/r2#2", &it));
        assert!(!one_repo_ref("12", &it));
    }

    #[test]
    fn plan_words_reads_the_quoted_phase_as_one_word() {
        assert_eq!(
            plan_words(r" --plan /p/x.md --phase 'P2 it'\''s done'"),
            ["--plan", "/p/x.md", "--phase", "P2 it's done"]
        );
        assert!(plan_words("").is_empty());
    }

    #[test]
    fn the_flags_a_landing_was_given_stand_in_for_a_phase_the_item_does_not_name() {
        let it = Value::obj(vec![(
            "land_flags",
            Value::Str(r"--plan /p/x.md --phase P1\ it\'s\ on".into()),
        )]);
        assert_eq!(
            plan_words(&land_args(&it)),
            ["--plan", "/p/x.md", "--phase", "P1 it's on"]
        );
        assert_eq!(land_args(&Value::obj(vec![])), "");
    }
}
