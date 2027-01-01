//! The rest of lib/queue.sh in Rust, the P237e part of the P237 part (kickcycle.rs re-exports it): the pass's
//! start of its queue under the gate (run_queue), the read that readies one pick of a round (start_item_prep:
//! the account, the cached or fresh lane verdict, the route and the floor words) and the queue item's skip
//! record (item_skip, from lib/core.sh). The round's own launch is kicklaunch.rs's.

use super::kickcycle::{pass_order, trainee_load};
use super::kicklaunch::{item_pinned, start_items};
use super::kickpace::{
    acct_room, gate, human_floor_start, item_headline, load_gateway_down, machine_why,
    review_floor_start, short_floor_start, FLOOR_SHUT,
};
use super::kickround::{place_store, Acct, STORE};
use super::pace::{gate_id, short_item};
use super::pass::settle;
use super::source_gate::Sources;
use super::switch::{dispatch_event, Pass};
use super::trainee_gate::Gate;
use super::{held, ladder, routing, runnow, skips, sys};
use fleet_base::call::say;
use fleet_base::json::{self, Value};
use fleet_store::machine::Machine;
use std::io::Write;

/// lib/queue.sh:33 `run_queue` <item json lines> <room> -- start up to <room> queued items nothing holds. The
/// machine-wide gates are asked once: presence is none of them, and a board-filled item starts under them as
/// the human's own items do. Under the dispatch hold the validate items go past it. Under a gate the human's urgent items go past the weekly pace alone, then, with
/// the room left, a class under its min_live; the rest of the queue stays held. A red waits here like any
/// item: no floor starts one past load, memory or the weekly pace (plan floors-obey-load P1).
/// A runnable item left waiting is BLOCKED, not NOOP: on 11-03 a gate held every pass for 7.5h and each one
/// published NOOP, which every dashboard showed green. A dispatch hold is BLOCKED the same way.
pub fn run_queue(pass: &mut Pass, items: &str, room: i64) -> Result<i32, String> {
    let head = items.lines().next().unwrap_or("");
    // `$(gate)`: a gate that cannot be read is no gate, as the bash's empty capture was
    let why = gate(pass).unwrap_or_default();
    if !why.is_empty() {
        pass.run.run_gated = true;
        let (before, sf) = (pass.run.started, pass.round.start_failed.clone());
        // One that started none leaves the hold's own BLOCKED to say: plain items may wait on it.
        let frc = review_floor_start(pass, items, &room.to_string(), &why)?;
        if frc != FLOOR_SHUT && (frc != 0 || pass.run.started != before) {
            return Ok(frc);
        }
        let frc = human_floor_start(pass, items, &room.to_string(), &why)?;
        if frc != FLOOR_SHUT && !(frc == 0 && launch_failed_only(pass, before, &sf)) {
            return Ok(frc);
        }
        let left = room - pass.run.started + before;
        let frc = short_floor_start(pass, items, &left.to_string(), &why)?;
        if frc != FLOOR_SHUT {
            return Ok(frc);
        }
        if pass.run.started != before {
            return Ok(0);
        }
        // the gate held the room read (room_flush)
        pass.run.room_held = format!("gate: {why}");
        let slug = json::parse(head.trim()).map_or_else(|| "null".into(), |v| v.at("slug").text());
        settle(pass, "BLOCKED", &format!("{why}, queue item {slug} waits"))?;
        item_skip(pass, head, gate_id(&why), "", "")?;
        if !pass.dry {
            return Ok(0);
        }
    }
    let ordered = pass_order(pass, &json::values(items));
    start_items(pass, &ordered, &room.to_string())
}

/// lib/queue.sh:516 `launch_failed_only` <started before> <START_FAILED before> -- a floor's starts were all
/// launches that failed: none started since, and START_FAILED grew.
fn launch_failed_only(pass: &Pass, before: i64, failed: &str) -> bool {
    pass.run.started == before && pass.round.start_failed != failed
}

/// lib/queue.sh:580 `start_item_prep` <item json> <i> -- ready round pick <i> (`pass.round.picks[i]`): its host,
/// slug, harness, floor, verdict, account, model and whether it waited on the weekly pace. rc 0 when it is
/// ready to launch (a dry run says what it would start and is ready too), 3 when usage cannot be read, which
/// ends the pass (the next item could not be routed either), 5 when no candidate it may run on has room (an
/// Opus item while only lazer-reserve has room, a pinned harness whose source is spent) or its project is
/// hidden here: the pass goes on to the next item, which may.
pub fn start_item_prep(pass: &mut Pass, item: &str, i: usize) -> Result<i32, String> {
    let it = json::parse(item.trim()).unwrap_or(Value::Null);
    let slug = it.at("slug").text();
    pass.round.picks[i] = super::kickround::RoundPick {
        slug: slug.clone(),
        host: pass.round.place_host.clone(),
        ..Default::default()
    };
    // A client's work project is hidden here (project_visible); agent-queue add refuses one, and this
    // catches an item queued before that guard or written by hand (ar-6083). A map that cannot be read
    // hides nothing.
    let reg = crate::registry();
    let project = fleet_store::queue::additem::key_of(reg.as_ref(), it.str_at("project"));
    let profile = Some(fleet_base::var("PROJECT_MACHINE_PROFILE"));
    let mut machine = Machine::new(profile, &crate::release_state::facts::quiet);
    if !project.is_empty() && reg.as_ref().is_some_and(|r| !machine.sees(r, &project)) {
        let why = format!("queue item {slug} is in {project}, a client's work project hidden on this machine: never started here");
        say(sys::TOOL, &why);
        // the slug, not the headline: a client's words stay off this chain log
        item_skip(pass, item, "hidden", &slug, "")?;
        return Ok(5);
    }
    if pass.dry {
        let (p, m, r) = (it.at("project"), it.at("mode"), it.at("priority"));
        let what = format!("{} {} {}", p.text(), m.text(), r.text());
        say(sys::TOOL, &format!("would start queue item {slug}: {what}"));
        return Ok(0);
    }
    // ACCT_* and SHORT_PASS are the bash's locals: a later gate reads afresh after this start.
    let short = pass.pace.short_pass;
    let kept = Acct::clear(pass);
    if short_item(&it) {
        pass.pace.short_pass = true;
    }
    let rc = prep_route(pass, &it, item, i, &slug);
    kept.restore(pass);
    pass.pace.short_pass = short;
    rc
}

/// start_item_prep past its dry run: the account read, the route and the pick's fields.
fn prep_route(
    pass: &mut Pass,
    it: &Value,
    item: &str,
    i: usize,
    slug: &str,
) -> Result<i32, String> {
    // Read again here, as launch does: in a round it is the pick's own read (PICK_ACCT_ROWS), seconds old,
    // never an earlier pick's. ACCT_WHY names the closest account and why its verdict refuses, as in gate.
    pass.round.acct_rc = acct_room(pass);
    // A trainee floor start spends no account: an account it cannot read holds it only when claude-acct gave
    // no answer at all, as then no source's room can be read either.
    if pass.round.acct_rc == 2 && (!pass.round.trainee_pass || pass.pace.acct_rows.is_empty()) {
        let why = format!(
            "queue item {slug} waits: account usage unreadable ({})",
            pass.pace.acct_why
        );
        settle(pass, "BLOCKED", &why)?;
        item_skip(pass, item, "usage", "", "")?;
        return Ok(3);
    }
    let routed = prep_verdict(pass, item, i, slug)?;
    let Routed {
        harness,
        model,
        host,
        why,
        verdict,
        ..
    } = routed;
    if harness.is_empty() {
        say(
            sys::TOOL,
            &format!("queue item {slug} has no source with room it may run on: {why}"),
        );
        pass.run.no_route.push(format!("{slug} ({why})"));
        pass.round.unrouted = true;
        if pass.round.acct_rc != 0 {
            pass.run.no_room = pass.pace.acct_why.clone();
            item_skip(pass, item, "room", "", "")?;
        } else {
            item_skip(pass, item, "no-route", "", "")?;
        }
        return Ok(5);
    }
    let floor = prep_floor(pass, it, item, &harness, &model, &verdict)?;
    // paced: Claude had no room for a start with no floor (no account had room, or this one went past its
    // pace), so a Claude item waited on the weekly pace beside it (passes.jsonl, agent-queue stats; ar-9852).
    let paced = pass.round.acct_rc == 1 || pass.pace.acct_past_pace;
    let acct = pass.pace.acct_dir.clone();
    let pick = &mut pass.round.picks[i];
    (pick.host, pick.harness, pick.floor) = (host, harness, floor);
    (pick.verdict, pick.acct, pick.model, pick.paced) = (verdict, acct, model, paced);
    Ok(0)
}

/// The route of a pick and the lane verdict it went by. Today's verdict for an item no source could take, or
/// no machine could place, skips it without asking model-lane again; route_place moves it first when a worker
/// now runs its harness, so a login this machine lacks never drops it (ar-11070). A start always classifies
/// afresh, and the start logs that verdict, so model-lane is asked once. Route's rc 2, claude its one
/// candidate, is kept on the cached verdict as claude_only (claude_only_skip); a verdict no source could take
/// is cached for the day (held.rs lane_cached_put).
fn prep_verdict(pass: &mut Pass, item: &str, i: usize, slug: &str) -> Result<Routed, String> {
    let host = pass.round.picks[i].host.clone();
    let cached = held::lanes()(slug);
    let mut routed = Routed::default();
    if cached != Value::Null {
        routed = route_place(pass, item, &cached.to_json(), &host)?;
    }
    if routed.rc != 0 {
        // The trainee floor's route reads only the floor's harness, so it leaves the flag as it is.
        let only = *cached.at("claude_only") == Value::Bool(true);
        if !pass.round.trainee_pass && only != (routed.rc == 2) {
            lane_cache(slug, routed.rc == 2, &cached.to_json());
        }
        return Ok(routed);
    }
    let mut verdict = String::new();
    let cloud = || sys::show(slug).is_some_and(|it| routing::cloud_routed(&it));
    if item_pinned(pass, item)? != 0 && !cloud() {
        let r = &pass.round;
        let ahead = r.room - r.n - pass.pace.start_pending - 1;
        verdict = lane_pick(pass, slug, "claude", ahead);
    }
    // A broken router is not a fact about the item: the next pass asks again.
    let mut routed = route_place(pass, item, &verdict, &host)?;
    if routed.rc != 0 && !verdict.is_empty() {
        lane_cache(slug, routed.rc == 2, &verdict);
    }
    routed.verdict = verdict;
    Ok(routed)
}

/// `store lane-cache <slug> <0|1>` <verdict>: the day's verdict of an item no source could take, 1 when claude
/// alone could try. Its write failing is said by the op and fails no start.
fn lane_cache(slug: &str, claude_only: bool, verdict: &str) {
    let only = if claude_only { "1" } else { "0" };
    let ran = STORE.call(&["lane-cache", slug, only]).stdin(verdict).run();
    if !ran.err.is_empty() {
        eprint!("{}", ran.err);
    }
}

/// lib/queue.sh:466 `lane_pick` <slug> <harness> <ahead> -> model-lane's verdict for a queued item with no
/// pinned model, or nothing; in a round of picks, the verdicts of the first <ahead> items of its pool too,
/// asked beside it and kept in PICK_SHARE (lanepick.rs).
fn lane_pick(pass: &Pass, slug: &str, harness: &str, ahead: i64) -> String {
    let ahead = ahead.to_string();
    let args = lane_pick_args(slug, harness, &ahead);
    let pool: Vec<String> = pass.round.pool.iter().map(Value::to_json).collect();
    let share = pass
        .round
        .pick_share
        .as_ref()
        .map(|d| d.display().to_string())
        .unwrap_or_default();
    let call = STORE.call(&args).stdin(&pool.join("\n"));
    let ran = call.env("PICK_SHARE", &share).run();
    if !ran.err.is_empty() {
        eprint!("{}", ran.err);
    }
    ran.out.trim_end_matches('\n').to_owned()
}

/// The `store lane-pick` words: the floor is the start's own (startrun.rs lock_item), a constant the entry
/// exported, never a setting (`setting` read it as empty, so a pick asked model-lane with `--floor ''`).
fn lane_pick_args<'a>(slug: &'a str, harness: &'a str, ahead: &'a str) -> [&'a str; 9] {
    let floor = crate::dispatch_constants::DISPATCH_LANE_FLOOR;
    [
        "lane-pick",
        "--floor",
        floor,
        "--harness",
        harness,
        "--ahead",
        ahead,
        "--",
        slug,
    ]
}

/// What route_place answers: ROUTE_HARNESS, ROUTE_MODEL (empty for claude, which runs the verdict's model),
/// ROUTE_HOST ('' for here) and ROUTE_WHY, its rc, and the verdict the route went by (start_item_prep's).
#[derive(Default, Debug, PartialEq)]
pub struct Routed {
    pub rc: i32,
    pub harness: String,
    pub model: String,
    pub host: String,
    pub why: String,
    pub verdict: String,
}

/// lib/hosts.sh:75 `route_place` <item json> <verdict json, or empty> <host> -- the one step that puts a start
/// on a machine (route.rs route_place): the first harness the item may take that a machine runs, cheapest
/// first, on the pick's place (<host>, '' for here) or moved off it. rc 1 with every refusal in its why, 2 when
/// claude was the one candidate, 3 when the item's own harness refuses it for what the item is, so no later
/// pass starts it (the op files its ask, stuck.rs refused_ask).
pub fn route_place(
    pass: &mut Pass,
    item: &str,
    verdict: &str,
    host: &str,
) -> Result<Routed, String> {
    // a move here from a worker is a start here, so this machine's pace holds it (SELF_PACE, a local)
    let pace = if host.is_empty() {
        String::new()
    } else {
        machine_why(pass)
    };
    let kept_pace = std::mem::replace(&mut pass.place.self_pace, pace);
    let kept_item = std::mem::replace(&mut pass.pace.place_item, item.to_owned());
    let read = route_read(pass, verdict, host);
    (pass.place.self_pace, pass.pace.place_item) = (kept_pace, kept_item);
    read
}

fn route_read(pass: &mut Pass, verdict: &str, host: &str) -> Result<Routed, String> {
    // in this pass, so it keeps both reads; neither fails the route
    let _ = trainee_load(pass);
    let _ = load_gateway_down(pass);
    let args = ["route-place", "--verdict", verdict, "--host", host];
    let text = place_store(pass, &args).unwrap_or_else(|e| {
        eprintln!("{e}");
        String::new()
    });
    Ok(routed(&text))
}

/// route-place's answer, `rc NUL harness NUL model NUL host NUL why NUL`; one that is not five fields is a
/// failed op, which picks no harness.
fn routed(text: &str) -> Routed {
    let f: Vec<&str> = text.split_terminator('\0').collect();
    match f[..] {
        [rc, harness, model, host, why] => Routed {
            rc: rc.parse().unwrap_or(1),
            harness: harness.into(),
            model: model.into(),
            host: host.into(),
            why: why.into(),
            verdict: String::new(),
        },
        _ => Routed {
            rc: 1,
            why: "held: store route-place failed, so no harness can be picked".into(),
            ..Routed::default()
        },
    }
}

/// lib/queue.sh:632 `prep_floor` <item json> -- start_item_prep's words for the floor or route its start goes
/// through, from its harness, model, verdict and account read.
fn prep_floor(
    pass: &mut Pass,
    it: &Value,
    item: &str,
    harness: &str,
    model: &str,
    verdict: &str,
) -> Result<String, String> {
    let (batch, trainee) = (pass.round.batch_pass, pass.round.trainee_pass);
    if harness == "claude" {
        return Ok(claude_floor(
            it,
            batch,
            pass.run.human_pass,
            pass.pace.short_pass && pass.pace.acct_past_pace,
        ));
    }
    let mut floor = if item_pinned(pass, item)? == 0 {
        format!(" on {harness} ({model}), the harness it is pinned to")
    } else if harness_sandbox(pass, harness)?.is_empty() {
        format!(" on {harness} ({model}), routed by model-lane")
    } else if direct(it, harness, model, verdict) {
        format!(" on {harness} ({model}), a direct run (model-lane promoted it for the class) it lands on CI with no review")
    } else {
        format!(" on {harness} ({model}), a trainee run (lanes.yaml trainee:) whose PR is reviewed before it lands")
    };
    if pass.round.acct_rc != 0 {
        floor += &format!(" while {}", pass.pace.acct_why);
    }
    if trainee {
        floor += ", on the trainee floor (lanes.yaml trainee:, a free slot)";
    }
    if batch {
        floor += BATCH_FLOOR;
    }
    Ok(floor)
}

const BATCH_FLOOR: &str = ", on the trainee floor: a batch review of the waiting trainee diffs";

/// The floor words of a claude start: the batch review's, the human floor's, the class floor's past the
/// weekly pace (`class_past`), else none.
fn claude_floor(it: &Value, batch: bool, human: bool, class_past: bool) -> String {
    if batch {
        return match it.str_at("pr_owner") {
            "" => format!(" on{}", &BATCH_FLOOR[4..]),
            owner => format!(" on the trainee floor: the {owner} session of a trainee's PR"),
        };
    }
    if human {
        let past = " on the human floor, past the weekly pace: ";
        if !it.str_at("plan").is_empty() {
            return format!("{past}a ready phase of a plan the human approved");
        }
        return match runnow::runs_now_label(it) {
            "urgent" => format!("{past}urgent from the human"),
            _ => format!("{past}the human's ask"),
        };
    }
    if class_past {
        return " on the class floor, past the weekly pace: its class is under its classes.json min_live".into();
    }
    String::new()
}

/// A sandboxed pair model-lane promoted for the item's class runs it directly (source_gate.rs direct_why).
fn direct(it: &Value, harness: &str, model: &str, verdict: &str) -> bool {
    let verdict = json::parse(verdict.trim()).unwrap_or(Value::Null);
    Gate::load().is_ok_and(|g| {
        Sources::load()
            .direct_why(&g, it, harness, model, &verdict)
            .is_none()
    })
}

/// lib/core.sh:300 `harness_sandbox` <harness> -> the lane sandbox HARNESSES names for it, or nothing.
pub fn harness_sandbox(pass: &mut Pass, harness: &str) -> Result<String, String> {
    let map = ladder::harness_map(&pass.harnesses);
    let sandbox = map.at("harnesses").at(harness).at("sandbox");
    Ok(if sandbox.truthy() {
        sandbox.text()
    } else {
        String::new()
    })
}

/// lib/core.sh:124 `item_skip` <item json> <gate id> [text] [cause] -- the queued item waits on <gate id>:
/// recorded in PASS_HELD with <cause> (default the gate id) on every call, and a `skipped` event with the why
/// `gate=<id>` when that is not the gate its last one named (ITEM_SKIPS), so an item held pass after pass
/// writes one event a gate. An id not in DISPATCH_GATES, the closed list, is said and writes no event. The
/// file is read at each call, not cached: a start (skips.rs clear) runs in its own process. A dry run writes
/// nothing.
pub fn item_skip(
    pass: &mut Pass,
    item: &str,
    gate: &str,
    text: &str,
    cause: &str,
) -> Result<i32, String> {
    if pass.dry {
        return Ok(0);
    }
    let it = json::parse(item.trim()).unwrap_or(Value::Null);
    let slug = it.str_at("slug");
    if slug.is_empty() {
        return Ok(0);
    }
    pass_held(slug, gate, if cause.is_empty() { gate } else { cause });
    let stamps = std::fs::read_to_string(sys::item_skips()).unwrap_or_default();
    if last_gate(&stamps, slug) == gate {
        return Ok(0);
    }
    let file = sys::or_home("DISPATCH_GATES", ".config/fleet-dispatch/gates.tsv");
    let gates = std::fs::read_to_string(&file).unwrap_or_default();
    if !known_gate(&gates, gate) {
        let why = format!("skipped: gate {gate} is not in {file}, no event for {slug}");
        say(sys::TOOL, &why);
        return Ok(0);
    }
    let text = if text.is_empty() {
        item_headline(&it)
    } else {
        text.to_owned()
    };
    let why = format!("gate={gate}");
    let project = it.str_at("project");
    let event = ["skipped", project, &text, "--item", slug, "--why", &why];
    // an event that did not go out stamps nothing, so the next hold tries it again
    if dispatch_event(pass, &event) != Ok(0) {
        return Ok(0);
    }
    skips::stamp(slug, gate);
    Ok(0)
}

/// The gate ITEM_SKIPS stamps the slug with, as the bash's awk printed it: each of its lines' gate, joined.
fn last_gate(stamps: &str, slug: &str) -> String {
    let gates: Vec<&str> = stamps
        .lines()
        .filter_map(|l| {
            let mut f = l.split('\t');
            (f.next() == Some(slug)).then(|| f.next().unwrap_or(""))
        })
        .collect();
    gates.join("\n")
}

/// DISPATCH_GATES lists the id: a line that is not a comment leads with it.
fn known_gate(gates: &str, gate: &str) -> bool {
    gates
        .lines()
        .filter(|l| !l.starts_with('#'))
        .any(|l| l.split('\t').next() == Some(gate))
}

/// PASS_HELD: `<slug> TAB <gate id> TAB <cause>`, each item the last real pass (and the kicks since) held; a
/// pass empties it before its triage (cmd_run).
pub(super) fn pass_held_file() -> String {
    fleet_base::env_set("PASS_HELD").unwrap_or_else(|| format!("{}/pass-held.tsv", sys::state()))
}

/// lib/core.sh pass_held <slug> <gate id> <cause> -- one line in PASS_HELD: the pass's own count of what it
/// held and why, which headroom reads as held_by. An append of one short line, so a round's launches write
/// beside each other; one it cannot write fails nothing.
fn pass_held(slug: &str, gate: &str, cause: &str) {
    let path = pass_held_file();
    let path = std::path::Path::new(&path);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let line = format!("{slug}\t{gate}\t{}\n", cause.replace('\t', " "));
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path);
    if let Ok(mut f) = file {
        let _ = f.write_all(line.as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_route_answer_is_five_fields_or_a_failed_op() {
        let got = routed("2\0codex\0gpt\0razer\0claude alone\0");
        assert_eq!(
            (got.rc, got.harness.as_str(), got.host.as_str()),
            (2, "codex", "razer")
        );
        assert_eq!(routed("1\0\0\0\0\0").why, "");
        assert_eq!(routed("1\0\0\0\0\0").rc, 1);
        let failed = routed("");
        assert_eq!(failed.rc, 1);
        assert!(failed.why.starts_with("held: store route-place failed"));
        assert!(failed.harness.is_empty());
    }

    #[test]
    fn a_claude_floor_names_the_floor_that_lifted_it() {
        let it = |s: &str| json::parse(s).unwrap();
        assert_eq!(
            claude_floor(&it(r#"{"slug":"a"}"#), true, false, false),
            " on the trainee floor: a batch review of the waiting trainee diffs"
        );
        assert_eq!(
            claude_floor(&it(r#"{"pr_owner":"fix-ci"}"#), true, true, true),
            " on the trainee floor: the fix-ci session of a trainee's PR"
        );
        assert_eq!(
            claude_floor(&it(r#"{"plan":"p.md"}"#), false, true, false),
            " on the human floor, past the weekly pace: a ready phase of a plan the human approved"
        );
        assert_eq!(
            claude_floor(&it(r#"{"slug":"a"}"#), false, false, true),
            " on the class floor, past the weekly pace: its class is under its classes.json min_live"
        );
        assert_eq!(
            claude_floor(&it(r#"{"slug":"a"}"#), false, false, false),
            ""
        );
    }

    #[test]
    fn a_skip_writes_its_event_once_a_gate_from_the_closed_list() {
        let stamps = "a\tfiles\t1\nb\tlive\t2\n";
        assert_eq!(last_gate(stamps, "a"), "files");
        assert_eq!(last_gate(stamps, "c"), "");
        let gates = "# id\twhy\nfiles\tlock\nhidden\tclient\n";
        assert!(known_gate(gates, "files"));
        assert!(!known_gate(gates, "# id"));
        assert!(!known_gate(gates, "room"));
    }

    // P239d: the round's lane pick read DISPATCH_LANE_FLOOR as a setting, which it is not, and asked
    // model-lane with no floor (fleet_dispatch_run_part8.bats, the model-lane pick carries the item's kind).
    #[test]
    fn a_rounds_lane_pick_asks_at_the_starts_floor() {
        let args = lane_pick_args("fix-menu", "", "2");
        assert_eq!(&args[..3], ["lane-pick", "--floor", "sonnet"]);
        assert_eq!(args[2], crate::dispatch_constants::DISPATCH_LANE_FLOOR);
        assert_eq!(&args[7..], ["--", "fix-menu"]);
    }
}
