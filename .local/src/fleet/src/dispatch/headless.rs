//! headless_land: a green parked PR is landed by agent-land with no lander session: 21 lander sessions on
//! 15 items (47 USD in 7 days to 2026-12-11) only ran agent-land on a PR already green (ar-9032, ar-9102).
//! agent-land starts as the transient user service fleet-land-<slug>, the item is stamped `headless_land:
//! <head> <host>`, and this answers at once: a merge-queue landing waits p50 973 s, p99 5263 s, past any
//! reap's lock (#5698 ran it inline and closed). agent-land moves the item to done itself, or parks it on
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
/// on the PR it lands, even once its head moves (agent-land merging its base up). Once it stops, its class
/// (LAND_STOPS, lib/end-reasons.conf, on the item as `land_stop:`) decides what comes next (ar-12394): a run
/// that ended on this host having said why is work to do, so it is Not and the one lander session it hands
/// to is briefed with that reason (brief.rs land); one that ended saying nothing is the named fault
/// `unknown`, said once, and a lander still takes it; a start that failed (the stamp or systemd-run) or a
/// stamp on another host, which this host cannot read, is started again headless once per head (Taken,
/// tried on the next pass, or here at once for another host's), then Not. Also Not, with no start, for a
/// Forgejo PR, a bare number, a multi-ref pr or a split item (agent-land clones only GitHub; a split
/// item's final landing is settle_partial's) and a forge it cannot read. The stamp goes first, so a started
/// unit always has one. Held, it is Taken and says why in the log: the PR stays parked with no lander, and
/// the next pass or green wake asks again. Under this machine's load with a worker open, Not with no stamp.
/// settle_item also calls it for a handed-off item whose PR merged, and start_merged for a queued one,
/// `head` its merge commit: agent-land then only records, and it waits out the load.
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
    let (at, on) = stamp.split_once(' ').unwrap_or((&stamp, &stamp));
    // A stamp with no host word names no other host, so it reads as this one's.
    if at == head && (on == host || !stamp.contains(' ')) {
        ended(slug, it, pr, h, &unit);
        return Land::Not;
    }
    if at == head && !again("elsewhere", it, h) {
        logline(&format!("queue item {slug}: headless agent-land of PR {pr} at {h} is stamped on {on}, where this reap cannot see it, and was started again once already; a lander session takes it"));
        return Land::Not;
    }
    // Held before the once is recorded, so a gate never spends it.
    if !held.why.is_empty() {
        return held_back(slug, it, pr, h, held);
    }
    if at == head {
        if !stopped(slug, it, &format!("elsewhere {h}"), &[]) {
            return Land::Not;
        }
        logline(&format!("queue item {slug}: headless agent-land of PR {pr} at {h} is stamped on {on}, where this reap cannot see it: started again headless here, once"));
    }
    if !set(
        slug,
        &[
            &format!("headless_land={head} {host}"),
            &format!("note=PR {pr} green at {h}; landing headless (unit {unit} on {host})"),
        ],
    ) {
        return failed_start(
            slug,
            it,
            pr,
            h,
            "stamp",
            "its headless_land stamp did not write",
        );
    }
    if !dispatch_land(&unit, pr, slug, it) {
        let what = format!("systemd-run --user --unit {unit} failed");
        return failed_start(slug, it, pr, h, "start", &what);
    }
    logline(&format!("queue item {slug}: PR {pr} green at {h}, landing headless by agent-land in unit {unit}, no lander session"));
    Land::Taken(Some(format!(
        "landing queue item {slug} headless (PR {pr} green at {h}, unit {unit})"
    )))
}

/// The stops that are started again headless once per head: a start that failed, and another host's run.
const AGAIN: [&str; 3] = ["stamp", "start", "elsewhere"];

/// Whether a landing that stopped as `stop` at head `h` is started headless again: a stop in AGAIN whose head
/// has not had its once (its land_stop is not one of AGAIN at `h`). Every other stop goes to a lander.
fn again(stop: &str, it: &Value, h: &str) -> bool {
    let was = key_text(it, "land_stop");
    let mut w = was.split_whitespace();
    let spent =
        matches!((w.next(), w.next()), (Some(s), Some(at)) if AGAIN.contains(&s) && at == h);
    AGAIN.contains(&stop) && !spent
}

/// A start that failed (`stop`, stamp or start): the first at this head is recorded with the stamp cleared,
/// so the next pass starts it headless again and does not read a run that never began as ended; Taken, no
/// lander. The second, or a record that did not write (so the once could not hold), goes to a lander: Not.
fn failed_start(slug: &str, it: &Value, pr: &str, h: &str, stop: &str, what: &str) -> Land {
    let v = format!("{stop} {h}");
    if again(stop, it, h) && stopped(slug, it, &v, &["headless_land="]) {
        logline(&format!("queue item {slug}: headless agent-land of PR {pr} at {h} not started ({what}); the next pass starts it headless once more, no lander session"));
        return Land::Taken(None);
    }
    stopped(slug, it, &v, &[]);
    logline(&format!("queue item {slug}: headless agent-land of PR {pr} at {h} not started again ({what}), so a lander session takes it"));
    Land::Not
}

/// A stamp for this head with no unit running here: the run ended without landing it. The last line its
/// agent-land wrote is the reason the lander is briefed with (`land_stop: ended <head> <why>`); with none,
/// it is the named fault `unknown <head>`, said in the log once per head.
fn ended(slug: &str, it: &Value, pr: &str, h: &str, unit: &str) {
    let field = format!("_SYSTEMD_USER_UNIT={unit}.service");
    let last = run(
        &[
            "journalctl",
            "--user",
            &field,
            "-n",
            "5",
            "-o",
            "cat",
            "--no-pager",
        ],
        &Opt::quiet(),
    );
    let why = said(&last.out);
    if why.is_empty() {
        let v = format!("unknown {h}");
        if it.at("land_stop").as_str() != Some(v.as_str()) && stopped(slug, it, &v, &[]) {
            logline(&format!("queue item {slug}: fault unknown: headless agent-land of PR {pr} at {h} (unit {unit}) ended without landing it and left no line saying why; a lander session takes it"));
        }
        return;
    }
    logline(&format!("queue item {slug}: headless agent-land of PR {pr} at {h} (unit {unit}) ended without landing it ({why}); a lander session takes it, briefed with that"));
    stopped(slug, it, &format!("ended {h} {why}"), &[]);
}

/// The last non-blank line of a unit's output, its control characters dropped and cut to 200 characters,
/// so it is one header value.
fn said(out: &str) -> String {
    let line = out
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    line.chars().filter(|c| !c.is_control()).take(200).collect()
}

/// Why the session-free landing stopped, on the item as `land_stop: <stop> <head>[ <why>]` (LAND_STOPS,
/// lib/end-reasons.conf), with the `also` fields. True once it is recorded: one already recorded is not
/// written again on the next reap pass (true, `also` unwritten). A write that fails is said in the log.
fn stopped(slug: &str, it: &Value, v: &str, also: &[&str]) -> bool {
    if it.at("land_stop").as_str() == Some(v) {
        return true;
    }
    let field = format!("land_stop={v}");
    let mut fields = vec![field.as_str()];
    fields.extend_from_slice(also);
    let ok = set(slug, &fields);
    if !ok {
        logline(&format!(
            "queue item {slug}: its land_stop ({v}) did not write"
        ));
    }
    ok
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
    let plan = plan_words(&plan_land_args(it));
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
    use super::{again, one_repo_ref, plan_words, said};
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

    fn stopped_at(v: &str) -> Value {
        Value::obj(vec![("land_stop", Value::Str(v.into()))])
    }

    #[test]
    fn a_failed_start_or_another_hosts_run_starts_again_once_per_head() {
        let none = Value::obj(vec![]);
        for stop in ["stamp", "start", "elsewhere"] {
            assert!(again(stop, &none, "abc1234"), "{stop} first");
            // its once spent at this head, by any stop of the three
            assert!(
                !again(stop, &stopped_at("start abc1234"), "abc1234"),
                "{stop} second"
            );
            assert!(!again(stop, &stopped_at("elsewhere abc1234"), "abc1234"));
            // a new head has its own once
            assert!(again(stop, &stopped_at("start def5678"), "abc1234"));
            // NEGATIVE CONTROL: a run that ended at this head does not spend it
            assert!(again(stop, &stopped_at("ended abc1234 why"), "abc1234"));
        }
    }

    #[test]
    fn work_to_do_and_an_unknown_reason_go_to_a_lander_not_headless() {
        let none = Value::obj(vec![]);
        for stop in ["ended", "unknown"] {
            assert!(!again(stop, &none, "abc1234"), "{stop}");
        }
    }

    #[test]
    fn said_is_the_last_line_with_words_cut_to_one_header_value() {
        assert_eq!(
            said("a\nmerge queue: checks failed\n\n  \n"),
            "merge queue: checks failed"
        );
        assert_eq!(said(""), "");
        assert_eq!(said("x\u{1b}[0my").as_str(), "x[0my");
        assert_eq!(said(&"z".repeat(300)).len(), 200);
    }
}
