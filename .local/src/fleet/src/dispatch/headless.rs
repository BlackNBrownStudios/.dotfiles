//! headless_land: a green parked PR is landed by agent-land with no lander session: 21 lander sessions on
//! 15 items (47 USD in 7 days to 2026-12-11) only ran agent-land on a PR already green (ar-9032, ar-9102).
//! agent-land starts as the transient user service fleet-land-<slug>, the item is stamped `headless_land:
//! <head> <host>`, and this answers at once: its gates and checks run past any reap's lock (#5698 ran it
//! inline and closed). agent-land moves the item to done itself, or parks it on
//! its validate item. A merged PR's landing that ended on a fault starts again hourly (land_merged).
//!
//! Its `fleet-dispatch store` op (cli.rs routes each call to this table):
//! headless-land [--held WHY [--remote 1]] -- SLUG PR HEAD < item   prints what it did; exit 0 taken, 1 a lander session takes it

use super::hostlive::on_host;
use super::key_text;
use super::marks::set;
use super::mergeask::short;
use super::op::{item, text_out, Ops};
use super::stuck::stood;
use super::sys::{self, forge_pr, is_repo_ref, logline, pr_dir, split_ref};
use crate::child::{run, Opt};
use crate::dispatch_constants::DISPATCH_ORPHAN_HOURS;
use crate::land::stage::plan_land_args;
use fleet_base::clock;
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

/// The start gate (settle_tree.rs land_gate): none while this machine goes down (its runners.<host> hold), or
/// under its own load (`why`, empty for none); a dispatch or fleet-wide runners hold leaves a land to run; under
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

/// A PR a headless agent-land can take: one GitHub ref of an item that is not split. ref-forge exits 0 for a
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
/// (LAND_STOPS, lib/end-reasons.conf, on the item as `land_stop:`, the one record of how it stopped) decides
/// what comes next (ar-12394): a run that ended on this host having said why is work to do, so it is Not
/// and the one lander session it hands to is briefed with that reason (brief.rs land); one that ended
/// saying nothing is the named fault `unknown`, said once, and a lander still takes it; a start that failed
/// (the stamp or systemd-run) or a stamp on another host whose unit that host does not report live is
/// started headless again once per head (`<stop> <head> again` once that try is spent too), then Not. Also
/// Not, with no start, for a Forgejo PR, a bare number, a multi-ref pr or a split item (agent-land clones
/// only GitHub; a split item's final landing is settle_partial's) and a forge it cannot read. The stamp goes
/// first, so a started unit always has one, and a failed start leaves it as it was. Held, it is Taken and
/// says why in the log: the PR stays parked with no lander, and the next pass or green wake asks again; a
/// gate never spends the once. Under this machine's load with a worker open, Not with no stamp. A merged PR
/// comes here through land_merged, `head` its merge commit: agent-land then only records, and it waits out the load.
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
    let was = Stop::of(it, h);
    match class(&stamp, head, &host, &was) {
        Class::Spent => {
            logline(&format!("queue item {slug}: headless agent-land of PR {pr} at {h} stopped again after its one start again ({}); a lander session takes it", was.stop));
            Land::Not
        }
        Class::Ended => {
            ended(slug, it, pr, h, &unit, &stamp);
            Land::Not
        }
        Class::ElsewhereAgain(on) => {
            logline(&format!("queue item {slug}: headless agent-land of PR {pr} at {h} is stamped on {on}, and was started again once already; a lander session takes it"));
            Land::Not
        }
        Class::Elsewhere(on) => {
            let live = ["systemctl", "--user", "is-active", "--quiet", unit.as_str()];
            if on_host(on, &live, &Opt::silent()).ok() {
                return Land::Taken(None);
            }
            // Held before the once is recorded, so a gate never spends it.
            if !held.why.is_empty() {
                return held_back(slug, it, pr, h, held);
            }
            if !stopped(slug, it, &format!("elsewhere {h}"), &[]) {
                return Land::Not;
            }
            logline(&format!("queue item {slug}: headless agent-land of PR {pr} at {h} is stamped on {on}, which does not report it live: started again headless here, once"));
            start(slug, it, (pr, head), &unit, &was, true)
        }
        Class::Start if !held.why.is_empty() => held_back(slug, it, pr, h, held),
        Class::Start => start(slug, it, (pr, head), &unit, &was, was.failed()),
    }
}

// mechanism: fixed gap between two headless starts that record one merged PR.
const LAND_RETRY_HOURS: i64 = 1;

/// headless_land for an item whose PR merged at commit OID (settle_item's handed-off one, start_merged's queued one),
/// and its start again: no lander session follows a merged PR, and what ends its run is mostly a fault that passes (an
/// API rate limit, a login, a checkout behind the merge), so a run at OID that ended is started again once an hour
/// while the caller's reap_stuck holds the item under `title`, until that asks the human at DISPATCH_ORPHAN_HOURS.
/// Why: #8265 merged at 08:03 on 2027-01-01, its one landing hit a login fault that had passed by morning, and its item
/// closed at 19:17.
pub(super) fn land_merged(
    slug: &str,
    it: &Value,
    (pr, oid): (&str, &str),
    held: &Held,
    title: &str,
) -> Land {
    if !(held.why.is_empty() && again_due(&sys::dir(), slug, it, (pr, oid), title)) {
        return headless_land(slug, it, pr, oid, held);
    }
    let h = short(oid);
    logline(&format!("queue item {slug}: headless agent-land of PR {pr} merged at {h} ended without recording it ({}): started again, hourly until it does", key_text(it, "land_stop")));
    start(
        slug,
        it,
        (pr, oid),
        &format!("fleet-land-{slug}"),
        &Stop::of(it, h),
        true,
    )
}

/// Whether the landing at OID that stands stuck under `title` is due another start: an hour stuck and an hour since its
/// last start (`headless_at:`, none on an item stamped before that field), not yet DISPATCH_ORPHAN_HOURS, and its unit
/// live neither here nor on the host it is stamped on. `dir` is the dispatch dir. The hour stuck comes first so the marker that ends the retries
/// always exists.
fn again_due(
    dir: &std::path::Path,
    slug: &str,
    it: &Value,
    (pr, oid): (&str, &str),
    title: &str,
) -> bool {
    let stamp = key_text(it, "headless_land");
    let mut words = stamp.split(' ');
    let (at, on) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
    let last = key_text(it, "headless_at").parse::<i64>().unwrap_or(0);
    if at != oid
        || clock::now() - last < LAND_RETRY_HOURS * 3600
        || !stood(dir, slug, title, LAND_RETRY_HOURS)
        || stood(dir, slug, title, DISPATCH_ORPHAN_HOURS)
        || !takes(pr, it)
    {
        return false;
    }
    let unit = format!("fleet-land-{slug}");
    let live = ["systemctl", "--user", "is-active", "--quiet", unit.as_str()];
    let elsewhere = !on.is_empty() && on != crate::hosts::short_name();
    !run(&live, &Opt::silent()).ok() && !(elsewhere && on_host(on, &live, &Opt::silent()).ok())
}

/// What a landing that is not running gets, read from its stamp (`<head> <host>`) and its land_stop at this
/// head, with no call: a spent start again, a run that ended here, another host's run started again once
/// already or not yet, or a start (fresh, or a failed start's try again). A start that failed left the
/// stamp as it was, so its stamp names no run. A stamp with no host word names no other host. One that says
/// `queue` ended when its PR entered the merge queue, so no host has a run of it to ask about. One held on a red
/// base did nothing yet, whatever stopped a run before it: it starts (redhold.rs held it while the base read red).
#[derive(Debug, PartialEq)]
enum Class<'a> {
    Spent,
    Ended,
    ElsewhereAgain(&'a str),
    Elsewhere(&'a str),
    Start,
}

/// The item's landing ended leaving its PR to dispatch (agent-land run/handoff.rs): in a merge queue (`<head> <host>
/// queue`) or held on a red base (`<head> <host> red <base>`).
pub(super) fn left_to_dispatch(it: &Value) -> bool {
    matches!(
        key_text(it, "headless_land").split(' ').nth(2),
        Some("queue" | "red")
    )
}

/// The base whose red ended the landing of HEAD before it merged anything, None for any other end or head.
pub(super) fn held_on<'a>(stamp: &'a str, head: &str) -> Option<&'a str> {
    let mut words = stamp.split(' ');
    let here = words.next() == Some(head) && words.nth(1) == Some("red");
    words.next().filter(|base| here && !base.is_empty())
}

/// The landing ended by putting its PR in the merge queue (`<head> <host> queue`, agent-land run/handoff.rs).
fn queued(stamp: &str) -> bool {
    stamp.split(' ').nth(2) == Some("queue")
}

fn class<'a>(stamp: &'a str, head: &str, host: &str, was: &Stop) -> Class<'a> {
    if held_on(stamp, head).is_some() {
        return Class::Start;
    }
    if was.spent() {
        return Class::Spent;
    }
    let mut words = stamp.split(' ');
    let (at, on) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
    if at != head || was.failed() {
        return Class::Start;
    }
    if queued(stamp) || on.is_empty() || on == host {
        Class::Ended
    } else if was.stop == "elsewhere" {
        Class::ElsewhereAgain(on)
    } else {
        Class::Elsewhere(on)
    }
}

/// The headless start: stamp (and when, `headless_at:`), then the unit. `retry` (a failed start's try again, another host's
/// run started here, or a merged PR's hourly start) is the once, so its own failure is spent; a failed start's try is marked `again` in the
/// stamp's write and cleared once its unit runs, so its end reads as a run's.
fn start(
    slug: &str,
    it: &Value,
    (pr, head): (&str, &str),
    unit: &str,
    was: &Stop,
    retry: bool,
) -> Land {
    let (h, host) = (short(head), crate::hosts::short_name());
    let mut fields = vec![
        format!("headless_land={head} {host}"),
        format!("headless_at={}", clock::now()),
        format!("note=PR {pr} green at {h}; landing headless (unit {unit} on {host})"),
    ];
    if was.failed() {
        fields.push(format!("land_stop={} {h} again", was.stop));
    }
    let fields: Vec<&str> = fields.iter().map(String::as_str).collect();
    if !set(slug, &fields) {
        let what = "its headless_land stamp did not write";
        return failed_start(slug, it, pr, (h, retry), "stamp", what);
    }
    if !dispatch_land(unit, (pr, head), slug, it) {
        let what = format!("systemd-run --user --unit {unit} failed");
        return failed_start(slug, it, pr, (h, retry), "start", &what);
    }
    if was.failed() && !set(slug, &["land_stop="]) {
        logline(&format!("queue item {slug}: its land_stop ({} {h} again) did not clear after its start again ran, so its end goes to a lander unread", was.stop));
    }
    logline(&format!("queue item {slug}: PR {pr} green at {h}, landing headless by agent-land in unit {unit}, no lander session"));
    Land::Taken(Some(format!(
        "landing queue item {slug} headless (PR {pr} green at {h}, unit {unit})"
    )))
}

/// The item's `land_stop:` read at head `h`: its stop, empty when it names another head, and whether it is
/// marked `again` (the one start again was spent).
struct Stop {
    stop: String,
    again: bool,
}

impl Stop {
    fn of(it: &Value, h: &str) -> Stop {
        let v = key_text(it, "land_stop");
        let w: Vec<&str> = v.split_whitespace().collect();
        let here = w.get(1) == Some(&h);
        Stop {
            stop: if here {
                w[0].to_string()
            } else {
                String::new()
            },
            again: here && w.get(2) == Some(&"again"),
        }
    }

    /// A start at this head failed (the stamp or systemd-run), so its stamp names no run.
    fn failed(&self) -> bool {
        matches!(self.stop.as_str(), "stamp" | "start")
    }

    /// Its one start again was spent and stopped too.
    fn spent(&self) -> bool {
        self.again && matches!(self.stop.as_str(), "stamp" | "start" | "elsewhere")
    }
}

/// A start that failed (`stop`, stamp or start), the stamp left as it was: the first at this head is
/// recorded, so the next pass starts it headless again; Taken, no lander. A try again's own failure (`retry`)
/// is recorded `again`, and that, or a record that did not write (so the once could not hold), goes to a
/// lander: Not.
fn failed_start(
    slug: &str,
    it: &Value,
    pr: &str,
    (h, retry): (&str, bool),
    stop: &str,
    what: &str,
) -> Land {
    if !retry && stopped(slug, it, &format!("{stop} {h}"), &[]) {
        logline(&format!("queue item {slug}: headless agent-land of PR {pr} at {h} not started ({what}); the next pass starts it headless once more, no lander session"));
        return Land::Taken(None);
    }
    if retry {
        stopped(slug, it, &format!("{stop} {h} again"), &[]);
    }
    logline(&format!("queue item {slug}: headless agent-land of PR {pr} at {h} not started ({what}), and it had its one start again; a lander session takes it"));
    Land::Not
}

/// A stamp for this head with no unit running here: the run ended without landing it. The last line its
/// agent-land wrote in the unit's latest invocation is the reason the lander is briefed with (`land_stop:
/// ended <head> <why>`); with none, it is the named fault `unknown <head>`, said in the log once per head.
/// One that ended in the merge queue is here because the queue let the PR go, whatever its last line was.
fn ended(slug: &str, it: &Value, pr: &str, h: &str, unit: &str, stamp: &str) {
    let why = if queued(stamp) {
        String::from("the merge queue let the PR go unmerged")
    } else {
        last_said(unit)
    };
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

/// What the unit's latest invocation wrote last: the unit name is per item, not per head, so an earlier
/// run's lines never stand in for this one's. Its invocation id is read from the newest journal entry about
/// the unit (the user manager's own lines name it); none read, or a run that wrote nothing, is empty.
fn last_said(unit: &str) -> String {
    let newest = run(
        &[
            "journalctl",
            "--user",
            "-u",
            unit,
            "-n",
            "1",
            "-o",
            "json",
            "--no-pager",
        ],
        &Opt::quiet(),
    );
    let Some(id) = invocation(&newest.out) else {
        return String::new();
    };
    let field = format!("_SYSTEMD_INVOCATION_ID={id}");
    let out = run(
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
    said(&out.out)
}

/// The invocation id one journal entry (journalctl -o json) names: the manager's USER_INVOCATION_ID or
/// INVOCATION_ID, or the process's own _SYSTEMD_INVOCATION_ID.
fn invocation(entry: &str) -> Option<String> {
    let e = fleet_base::json::parse(entry.lines().last()?)?;
    [
        "USER_INVOCATION_ID",
        "INVOCATION_ID",
        "_SYSTEMD_INVOCATION_ID",
    ]
    .iter()
    .find_map(|k| e.at(k).as_str().filter(|v| !v.is_empty()).map(String::from))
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

/// Why the session-free landing stopped, on the item as `land_stop: <stop> <head>[ <why>| again]` (LAND_STOPS,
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
/// by hand from a session claims nothing for it. A PR that is the human's to merge, or that
/// they approved at `head` (brief::merge_approved), lands pinned to it with `--head`, so a push after their yes is
/// refused unmerged (ar-12395).
fn dispatch_land(unit: &str, (pr, head): (&str, &str), slug: &str, it: &Value) -> bool {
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
    if super::brief::theirs(it) || super::brief::merge_approved(it, head).is_some() {
        w.extend(["--head", head]);
    }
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
    use super::{
        again_due, class, headless_land, held_on, invocation, land_args, left_to_dispatch,
        one_repo_ref, plan_words, said, Class, Held, Land, Stop,
    };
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

    #[test]
    fn the_stop_reads_at_this_head_and_marks_a_spent_start_again() {
        let at = |v: &str| {
            Stop::of(
                &Value::obj(vec![("land_stop", Value::Str(v.into()))]),
                "abc1234",
            )
        };
        assert!(at("start abc1234").failed() && !at("start abc1234").spent());
        assert!(at("stamp abc1234 again").spent() && at("elsewhere abc1234 again").spent());
        // NEGATIVE CONTROLS: another head's stop, a run that ended, and an unknown one spend nothing
        for v in [
            "start def5678 again",
            "ended abc1234 again and more",
            "unknown abc1234",
            "",
        ] {
            assert!(!at(v).spent(), "{v}");
        }
        assert!(!at("ended abc1234 why").failed() && !at("start def5678").failed());
    }

    #[test]
    fn a_landing_left_to_dispatch_is_named_by_how_it_ended() {
        let left = |stamp: &str| {
            left_to_dispatch(&Value::obj(vec![(
                "headless_land",
                Value::Str(stamp.into()),
            )]))
        };
        assert!(left("abc host queue") && left("abc host red main"));
        assert!(!left("abc host") && !left(""));
        assert_eq!(held_on("abc host red main", "abc"), Some("main"));
        // NEGATIVE CONTROLS: a fix pushed since, a queue's end, a run's stamp, one that names no base
        for stamp in [
            "old host red main",
            "abc host queue",
            "abc host",
            "abc host red",
            "",
        ] {
            assert_eq!(held_on(stamp, "abc"), None, "{stamp}");
        }
    }

    /// The base is green again: the held PR lands headless, whatever stopped an earlier run of its head.
    #[test]
    fn a_landing_a_red_base_ended_starts_again_on_any_host() {
        for stop in ["", "ended abc why", "start abc again", "elsewhere abc"] {
            let was = Stop::of(
                &Value::obj(vec![("land_stop", Value::Str(stop.into()))]),
                "abc",
            );
            assert_eq!(
                class("abc far red main", "abc", "me", &was),
                Class::Start,
                "{stop}"
            );
        }
    }

    #[test]
    fn the_class_reads_the_stamp_and_the_stop_with_no_call() {
        let stop = |v: &str| {
            Stop::of(
                &Value::obj(vec![("land_stop", Value::Str(v.into()))]),
                "abc123456789",
            )
        };
        let (h, me) = ("abc1234567890def", "me");
        assert_eq!(class(&format!("{h} me"), h, me, &stop("")), Class::Ended);
        assert_eq!(class(h, h, me, &stop("")), Class::Ended);
        // it ended in the merge queue: no run to ask its host about
        assert_eq!(
            class(&format!("{h} far queue"), h, me, &stop("")),
            Class::Ended
        );
        assert_eq!(
            class(&format!("{h} far"), h, me, &stop("")),
            Class::Elsewhere("far")
        );
        assert_eq!(
            class(&format!("{h} far"), h, me, &stop("elsewhere abc123456789")),
            Class::ElsewhereAgain("far")
        );
        // a failed start's stamp names no run; another head's stamp is a fresh start
        assert_eq!(
            class(&format!("{h} me"), h, me, &stop("start abc123456789")),
            Class::Start
        );
        assert_eq!(class("0ld me", h, me, &stop("")), Class::Start);
        assert_eq!(
            class(&format!("{h} me"), h, me, &stop("stamp abc123456789 again")),
            Class::Spent
        );
    }

    #[test]
    fn the_invocation_is_the_newest_entrys_manager_or_process_id() {
        assert_eq!(
            invocation("{\"USER_INVOCATION_ID\":\"u1\"}").as_deref(),
            Some("u1")
        );
        assert_eq!(
            invocation("x\n{\"_SYSTEMD_INVOCATION_ID\":\"p1\"}").as_deref(),
            Some("p1")
        );
        assert_eq!(invocation("{\"MESSAGE\":\"m\"}"), None);
        assert_eq!(invocation(""), None);
    }

    /// Item x on GitHub PR o/r#7, its fields `extra`, read under a script that answers its queue, forge and
    /// logger: no fleet-land-x unit active here, systemd-run exiting RUN, the journal printing JOURNAL.
    /// The other host far-host answers its own is-active with FAR (a narrower needle, so it goes first).
    fn world(
        extra: &str,
        run: i32,
        journal: &str,
        far: i32,
    ) -> (fleet_base::test_util::calls::Script, Value) {
        let s = fleet_base::test_util::calls::Script::new();
        s.on("far-host systemctl", far, "", "")
            .ok("agent-queue show x --json", r#"{"file":"f"}"#)
            .ok("agent-core forge dir o/r#7", "/r/p")
            .on("agent-core forge ref-forge o/r#7", 1, "", "")
            .on("systemctl --user is-active --quiet fleet-land-x", 3, "", "")
            .ok(
                "journalctl --user -u fleet-land-x",
                r#"{"USER_INVOCATION_ID":"i1"}"#,
            )
            .ok("journalctl --user _SYSTEMD_INVOCATION_ID=i1", journal)
            .ok("logger", "")
            .ok("agent-queue set x", "")
            .on("systemd-run", run, "", "");
        let it = fleet_base::json::parse(&format!(
            r#"{{"slug":"x","file":"f","pr":"o/r#7","project":"p"{extra}}}"#
        ))
        .unwrap();
        (s, it)
    }

    /// The unit starts, counted as calls: a log line that names systemd-run is not one.
    fn started(s: &fleet_base::test_util::calls::Script) -> usize {
        s.log()
            .iter()
            .filter(|l| l.starts_with("systemd-run "))
            .count()
    }

    const FREE: Held = Held {
        why: "",
        remote: false,
    };
    const HEAD: &str = "abc1234567890def";

    fn here(extra: &str) -> String {
        format!(
            r#","headless_land":"{HEAD} {}"{extra}"#,
            crate::hosts::short_name()
        )
    }

    #[test]
    fn a_run_that_ended_saying_why_goes_to_one_lander_briefed_with_it() {
        let (s, it) = world(
            &here(""),
            0,
            "merging\nmerge queue: required check failed\n",
            3,
        );
        assert!(matches!(
            headless_land("x", &it, "o/r#7", HEAD, &FREE),
            Land::Not
        ));
        assert_eq!(
            s.count("land_stop=ended abc123456789 merge queue: required check failed"),
            1,
            "{:?}",
            s.log()
        );
        // NEGATIVE CONTROL: no headless start again
        assert_eq!(started(&s), 0, "{:?}", s.log());
    }

    #[test]
    fn a_pr_its_merge_queue_let_go_goes_to_one_lander_told_so_with_no_journal_read() {
        let stamp = format!(r#","headless_land":"{HEAD} far-host queue""#);
        let (s, it) = world(&stamp, 0, "PR queued", 0);
        assert!(matches!(
            headless_land("x", &it, "o/r#7", HEAD, &FREE),
            Land::Not
        ));
        let why = "land_stop=ended abc123456789 the merge queue let the PR go unmerged";
        assert_eq!(s.count(why), 1, "{:?}", s.log());
        assert_eq!(s.count("journalctl"), 0, "{:?}", s.log());
        assert_eq!(started(&s), 0, "{:?}", s.log());
    }

    #[test]
    fn a_run_that_ended_saying_nothing_is_the_named_fault_unknown() {
        let (s, it) = world(&here(""), 0, "", 3);
        assert!(matches!(
            headless_land("x", &it, "o/r#7", HEAD, &FREE),
            Land::Not
        ));
        assert_eq!(
            s.count("land_stop=unknown abc123456789"),
            1,
            "{:?}",
            s.log()
        );
        assert_eq!(s.count("fault unknown"), 1, "{:?}", s.log());
        assert_eq!(started(&s), 0, "{:?}", s.log());
    }

    #[test]
    fn a_failed_start_starts_again_headless_once_then_goes_to_a_lander() {
        let (s, it) = world("", 1, "", 3);
        assert!(matches!(
            headless_land("x", &it, "o/r#7", HEAD, &FREE),
            Land::Taken(None)
        ));
        assert_eq!(s.count("land_stop=start abc123456789"), 1, "{:?}", s.log());
        // the next pass: its stamp names the failed start, not a run, so no journal read and one start again
        let (s, it) = world(&here(r#","land_stop":"start abc123456789""#), 1, "", 3);
        assert!(matches!(
            headless_land("x", &it, "o/r#7", HEAD, &FREE),
            Land::Not
        ));
        assert_eq!(s.count("journalctl"), 0, "{:?}", s.log());
        assert_eq!(started(&s), 1, "{:?}", s.log());
        assert!(
            s.count("land_stop=start abc123456789 again") > 0,
            "{:?}",
            s.log()
        );
        // spent: a lander, no third start
        let (s, it) = world(
            &here(r#","land_stop":"start abc123456789 again""#),
            0,
            "",
            3,
        );
        assert!(matches!(
            headless_land("x", &it, "o/r#7", HEAD, &FREE),
            Land::Not
        ));
        assert_eq!(started(&s), 0, "{:?}", s.log());
    }

    #[test]
    fn a_start_again_that_runs_clears_its_mark_and_a_gate_never_spends_it() {
        let (s, it) = world(&here(r#","land_stop":"stamp abc123456789""#), 0, "", 3);
        assert!(matches!(
            headless_land("x", &it, "o/r#7", HEAD, &FREE),
            Land::Taken(Some(_))
        ));
        assert_eq!(s.count("agent-queue set x land_stop="), 1, "{:?}", s.log());
        let held = Held {
            why: "held: load 40",
            remote: false,
        };
        let (s, it) = world(&here(r#","land_stop":"start abc123456789""#), 0, "", 3);
        assert!(matches!(
            headless_land("x", &it, "o/r#7", HEAD, &held),
            Land::Taken(None)
        ));
        assert_eq!(s.count("agent-queue set"), 0, "{:?}", s.log());
    }

    #[test]
    fn another_hosts_run_starts_here_once_unless_that_host_reports_it_live() {
        let other = format!(r#","headless_land":"{HEAD} far-host""#);
        let (s, it) = world(&other, 0, "", 3);
        assert!(matches!(
            headless_land("x", &it, "o/r#7", HEAD, &FREE),
            Land::Taken(Some(_))
        ));
        assert_eq!(
            s.count("land_stop=elsewhere abc123456789"),
            1,
            "{:?}",
            s.log()
        );
        assert_eq!(started(&s), 1, "{:?}", s.log());
        // live there: no second agent-land
        let (s, it) = world(&other, 0, "", 0);
        assert!(matches!(
            headless_land("x", &it, "o/r#7", HEAD, &FREE),
            Land::Taken(None)
        ));
        assert_eq!(started(&s), 0, "{:?}", s.log());
        // started again once already: a lander
        let (s, it) = world(
            &format!(r#"{other},"land_stop":"elsewhere abc123456789""#),
            0,
            "",
            3,
        );
        assert!(matches!(
            headless_land("x", &it, "o/r#7", HEAD, &FREE),
            Land::Not
        ));
        assert_eq!(started(&s), 0, "{:?}", s.log());
    }

    /// The dispatch dir of one again_due test, its stuck marker for x first standing SECS ago under `t`.
    fn stuck_for(name: &str, secs: i64) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("land-again-{name}-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("stuck")).unwrap();
        let first = fleet_base::clock::now() - secs;
        std::fs::write(dir.join("stuck/x"), format!("{first} 0\nt\n")).unwrap();
        dir
    }

    /// again_due of item x, its marker SECS old and its last start LAST seconds ago (none recorded when None).
    fn due(name: &str, secs: i64, last: Option<i64>, stamp: &str, far: i32) -> bool {
        let at = last.map_or(String::new(), |s| {
            format!(r#","headless_at":"{}""#, fleet_base::clock::now() - s)
        });
        let (_s, it) = world(&format!("{stamp}{at}"), 0, "", far);
        let dir = stuck_for(name, secs);
        let got = again_due(&dir, "x", &it, ("o/r#7", HEAD), "t");
        std::fs::remove_dir_all(&dir).unwrap();
        got
    }

    /// #8265 merged at 08:03 on 2027-01-01, its one landing met a fault that passed, and its item closed at 19:17.
    #[test]
    fn a_merged_prs_ended_landing_is_due_again_an_hour_after_its_last_start_until_the_ask() {
        let ended = here(r#","land_stop":"ended abc123456789 API rate limit""#);
        assert!(due("hour", 3700, Some(3700), &ended, 3));
        // an item stamped before headless_at: is due once it stood an hour
        assert!(due("legacy", 3700, None, &ended, 3));
        // NEGATIVE CONTROLS: under an hour since its last start, or stuck for less, or already the human's ask
        assert!(!due("fresh", 3700, Some(3000), &ended, 3));
        assert!(!due("short", 3000, None, &ended, 3));
        assert!(!due("asked", 72 * 3600 + 60, Some(3700), &ended, 3));
        // a stamp at the PR's head, not its merge, is headless_land's first start
        let head = r#","headless_land":"def000 h""#;
        assert!(!due("head", 3700, Some(3700), head, 3));
        // on another host: due unless that host reports the unit live
        let far = format!(r#","headless_land":"{HEAD} far-host""#);
        assert!(due("far", 3700, Some(3700), &far, 3));
        assert!(!due("farlive", 3700, Some(3700), &far, 0));
    }

    #[test]
    fn an_open_prs_ended_landing_never_starts_again_however_old() {
        let (s, it) = world(&here(r#","headless_at":"1""#), 0, "API rate limit", 3);
        assert!(matches!(
            headless_land("x", &it, "o/r#7", HEAD, &FREE),
            Land::Not
        ));
        assert_eq!(started(&s), 0, "{:?}", s.log());
    }
}
