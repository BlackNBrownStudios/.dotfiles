//! What reap does with an item whose session is gone, driven through settle_item, settle_sessionless and
//! reap_settle over scripted calls: which move the queue is asked for, and what is left alone.
use super::settle::{claude_gone, reap_confirm};
use super::settle_state::Settle;
use super::settle_tree::*;
use super::switch::Pass;
use crate::runtypes::RunTypes;
use fleet_base::json::{self, Value};
use fleet_base::test_util::calls::Script;
use fleet_base::test_util::{write, Scratch};

const RT: &str = r#"{"run_types":{
  "claude":{"kind":"harness","default":true,"harnesses":["claude","lazer"],"end_classifier":"claude","liveness":"panel","process_match":""},
  "codex":{"kind":"harness","default":false,"harnesses":["codex"],"end_classifier":"codex","liveness":"process","process_match":"agent-codex (run|resume)"}}}"#;

fn it(text: &str) -> Value {
    json::parse(text).expect("item json")
}

/// A codex item whose run was on the worker `far`, so why it ended is that host's answer.
fn far(more: &str) -> Value {
    it(&format!(
        r#"{{"slug":"t","state":"running","project":"game","agent":"codex","host":"far","sessions":"c1"{more}}}"#
    ))
}

/// A reap over scripted calls: the machine's files under one scratch folder, no hold set.
struct Reap {
    s: Script,
    pass: Pass,
    _scratch: Scratch,
}

fn reap(name: &str) -> Reap {
    let scratch = Scratch::new(name);
    let d = &scratch.0;
    write(&d.join("run-types.json"), RT);
    write(&d.join("harnesses.json"), r#"{"harnesses":{}}"#);
    write(&d.join("map.json"), r#"{"paths":{}}"#);
    let s = Script::new();
    for (k, f) in [
        ("DISPATCH_RUN_TYPES", "run-types.json"),
        ("DISPATCH_HARNESSES", "harnesses.json"),
        ("DISPATCH_PROJECT_MAP", "map.json"),
        ("FLEET_DISPATCH_STATE", "state"),
    ] {
        s.env(k, d.join(f).to_str().unwrap());
    }
    s.env(
        "AGENT_FACTORY_DIR",
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../tests/fixtures/factory/factory"
        ),
    );
    let pass = Pass {
        dir: d.join("state"),
        parked_dir: d.join("parked"),
        fleet_host: "here".into(),
        profiles: RunTypes::parse("rt", RT),
        ..Pass::default()
    };
    Reap {
        s,
        pass,
        _scratch: scratch,
    }
}

impl Reap {
    /// The run's end as its host names it, empty for none.
    fn ended(self, why: &str) -> Reap {
        self.s.ok("fleet-host-run far fleet-dispatch item-end", why);
        self
    }

    /// The calls a settle may make whose answers no test reads, after a test's own rules; nothing is held.
    fn settle(&mut self, item: &Value) {
        self.settle_lost(item, "", "");
    }

    fn settle_lost(&mut self, item: &Value, host: &str, why: &str) {
        self.quiet();
        settle_item(&mut self.pass, "t", "s1", host, why, Some(item)).unwrap();
    }

    fn quiet(&self) {
        self.s
            .ok("logger", "")
            .on("agent-queue after-open", 1, "", "")
            .ok("agent-queue", "")
            .ok("agent-ask", "")
            .ok("agent-hold", "")
            .ok("notes ingest", "");
    }

    #[track_caller]
    fn one(&self, needle: &str) {
        assert_eq!(self.s.count(needle), 1, "{needle}: {:#?}", self.s.log());
    }

    #[track_caller]
    fn none(&self, needle: &str) {
        assert_eq!(self.s.count(needle), 0, "{needle}: {:#?}", self.s.log());
    }
}

#[test]
fn a_run_that_ended_with_no_pr_fails_its_item_with_the_reason() {
    let mut r = reap("flow-failed").ended("unauthorized");
    r.settle(&far(r#","note":"half done""#));
    r.one("agent-queue move t done --status failed --end unauthorized --if running");
    r.one("(end_reason: unauthorized); was: half done");
    drop(r);
    // An end no record explains is `stopped`.
    let mut r = reap("flow-stopped").ended("");
    r.settle(&far(""));
    r.one("agent-queue move t done --status failed --end stopped --if running");
}

#[test]
fn a_refused_codex_run_reads_refused_without_asking_its_worker() {
    let mut r = reap("flow-refused");
    r.settle(&far(r#","end_reason":"refused""#));
    r.one("agent-queue move t done --status failed --end refused --if running");
    r.none("fleet-host-run");
}

#[test]
fn a_usage_limit_requeues_the_item_with_or_without_an_open_pr() {
    let mut r = reap("flow-limit").ended("limit");
    r.settle(&far(r#","from":"human""#));
    r.one("fleet-host-run far fleet-dispatch item-end codex c1");
    r.one("agent-queue move t queued --end limit --if running");
    r.one("the plan's usage limit; requeued (end_reason: limit)");
    // Its next start waits for the plan's room, so a hand-started item is not started now.
    r.none("agent-queue start");
    r.none("done --status");
    drop(r);
    let mut r = reap("flow-limit-pr").ended("limit");
    r.pass.pr_snap.insert("o/r#4".into(), "OPEN -".into());
    r.settle(&far(r#","pr":"o/r#4""#));
    r.one("agent-queue move t queued --end limit --if running");
    r.one("the plan's usage limit, with PR o/r#4 open; requeued");
    r.none("pr=");
    r.none("agent-queue move t review");
}

#[test]
fn an_open_pr_puts_the_item_in_review() {
    let mut r = reap("flow-open").ended("stopped");
    r.pass.pr_snap.insert("o/r#4".into(), "OPEN -".into());
    r.settle(&far(r#","pr":"o/r#4""#));
    r.one("agent-queue move t review --end stopped --if running");
    r.one("session s1 ended with PR o/r#4 open (end_reason: stopped)");
}

#[test]
fn a_pr_its_forge_cannot_read_moves_nothing() {
    let mut r = reap("flow-pr-unread").ended("");
    r.s.ok("agent-core forge dir", "/tmp")
        .on("agent-core forge view", 1, "", "no answer");
    r.settle(&far(r#","pr":"o/r#4""#));
    r.none("agent-queue move");
    r.none("note=");
}

#[test]
fn a_refused_move_writes_no_note() {
    // The item moved on while its PR was read: the note would be written over its new run's.
    let mut r = reap("flow-moved").ended("");
    r.s.on("agent-queue move", 1, "", "t is queued");
    r.pass.pr_snap.insert("o/r#4".into(), "OPEN -".into());
    r.settle(&far(r#","pr":"o/r#4""#));
    r.one("agent-queue move t review --if running");
    r.none("note=");
    drop(r);
    let mut r = reap("flow-moved-failed").ended("");
    r.s.on("agent-queue move", 1, "", "t is queued");
    r.settle(&far(""));
    r.one("agent-queue move t done --status failed");
    r.none("note=");
}

#[test]
fn a_merge_is_recorded_before_the_close_and_one_with_no_commit_closes_nothing() {
    let mut r = reap("flow-merged");
    r.pass
        .pr_snap
        .insert("o/r#4".into(), "MERGED abc1234".into());
    r.settle(&far(r#","pr":"o/r#4""#));
    r.one("agent-queue move t done --status ok --if running --why reaped: PR o/r#4 merged");
    let (set, _) = r.s.span("agent-queue set t merged=abc1234");
    let (close, _) = r.s.span("agent-queue move t done");
    assert!(set < close, "{:#?}", r.s.log());
    drop(r);
    let mut r = reap("flow-merged-bare");
    r.pass.pr_snap.insert("o/r#4".into(), "MERGED -".into());
    r.settle(&far(r#","pr":"o/r#4""#));
    r.none("agent-queue move");
    r.none("merged=");
    drop(r);
    // A refused record leaves the item, so the next pass records it.
    let mut r = reap("flow-merged-refused");
    r.s.on("agent-queue set t merged=", 1, "", "locked");
    r.pass
        .pr_snap
        .insert("o/r#4".into(), "MERGED abc1234".into());
    r.settle(&far(r#","pr":"o/r#4""#));
    r.none("agent-queue move");
}

/// A reap of the item on o/r#4, closed with `comment` as the land brief has a lander close a superseded PR, and the
/// PR it names reading `line`.
fn closed_for(name: &str, comment: &str, line: &str) -> Reap {
    let mut r = reap(name).ended("");
    let close = format!(
        r#"{{"closedAt":"2026-12-31T17:51:41Z","comments":[{{"body":"{comment}","createdAt":"2026-12-31T17:51:41Z"}}]}}"#
    );
    r.s.ok("agent-core forge dir", "/tmp")
        .ok("closedAt,comments", &close)
        .ok("agent-core forge view", "{}")
        // The item's own PR is read twice, by the settle and by `replaced`, then the PR it names.
        .ok("agent-core pr-ci line", "CLOSED -")
        .ok("agent-core pr-ci line", "CLOSED -")
        .ok("agent-core pr-ci line", line);
    r.pass.pr_snap.insert("o/r#4".into(), "CLOSED -".into());
    r
}

#[test]
fn a_pr_closed_for_a_merged_one_closes_the_item_landed_by_other() {
    // ar-12468's #7696, closed for the merged #7841 (run af601ec5), was stamped failed (ar-13462).
    let said = "Closing: superseded by #9 at bde58d6bc612 on main; the current diff is empty.";
    let mut r = closed_for("flow-superseded", said, "MERGED abc1234");
    r.settle(&far(r#","pr":"o/r#4""#));
    r.one("agent-queue move t done --status ok --if running --end landed_by_other --why landed by o/r#9, which superseded PR o/r#4");
    r.one("agent-queue set t pr=o/r#9 merged=abc1234");
    r.none("--status failed");
    drop(r);
    // A refused close puts the item's own PR back, so the next pass reads the replacement again.
    let mut r = closed_for("flow-superseded-refused", said, "MERGED abc1234");
    r.s.on("agent-queue move t done", 1, "", "locked");
    r.settle(&far(r#","pr":"o/r#4""#));
    let (set, _) = r.s.span("agent-queue set t pr=o/r#9 merged=abc1234");
    let (back, _) = r.s.span("agent-queue set t pr=o/r#4 merged=");
    assert!(set < back, "{:#?}", r.s.log());
    drop(r);
    // A refused record closes nothing.
    let mut r = closed_for("flow-superseded-unrecorded", said, "MERGED abc1234");
    r.s.on("agent-queue set t pr=", 1, "", "locked");
    r.settle(&far(r#","pr":"o/r#4""#));
    r.none("agent-queue move");
}

#[test]
fn a_pr_closed_for_one_not_merged_fails_the_item() {
    // NEGATIVE CONTROL: ar-13211's #8158 named #8173, still open, so nothing had landed the work.
    let said =
        "superseded by #9: the same gate there. #9 is still open: reopen this if it is dropped.";
    for (name, comment, line) in [
        ("flow-superseded-open", said, "OPEN -"),
        ("flow-closed-stale", "went stale", "MERGED abc1234"),
    ] {
        let mut r = closed_for(name, comment, line);
        r.settle(&far(r#","pr":"o/r#4""#));
        r.one("agent-queue move t done --status failed --end stopped --if running");
        r.none("landed_by_other");
    }
}

#[test]
fn a_recorded_merge_closes_with_no_forge_read() {
    let mut r = reap("flow-recorded");
    r.settle(&far(r#","pr":"o/r#4","merged":"abc1234""#));
    r.one("agent-queue move t done --status ok");
    r.none("forge");
    r.none("merged=");
}

#[test]
fn a_report_closes_the_item_ok() {
    let mut r = reap("flow-report");
    r.settle(&far(r#","report":"docs/x.md""#));
    r.one("agent-queue move t done --status ok --if running --why reaped: report docs/x.md");
    r.none("fleet-host-run");
}

#[test]
fn an_unread_ask_list_or_a_state_past_running_moves_nothing() {
    let mut r = reap("flow-asks");
    r.s.on("agent-ask list", 1, "", "no store");
    r.settle(&far(""));
    r.none("agent-queue move");
    drop(r);
    let mut r = reap("flow-done");
    let mut done = far("");
    done.put("state", Value::Str("done".into()));
    r.settle(&done);
    r.none("agent-queue move");
}

#[test]
fn a_run_ended_before_what_it_waits_after_goes_back_to_its_row() {
    let mut r = reap("flow-after").ended("");
    r.s.ok("agent-queue after-open t", "ar-1");
    r.settle(&far(r#","after":"ar-1""#));
    r.one("agent-queue return t --class wait --why session s1 ended before ar-1, which it waits after");
    r.none("agent-queue move");
    drop(r);
    // NEGATIVE CONTROL: with no row to go back to, it fails as any run.
    let mut r = reap("flow-after-rowless").ended("");
    r.s.ok("agent-queue after-open t", "ar-1")
        .on("agent-queue return", 1, "", "no row");
    r.settle(&far(r#","after":"ar-1""#));
    r.one("agent-queue move t done --status failed");
}

#[test]
fn a_pause_requeues_a_stopped_run_and_starts_nothing() {
    let held = "held: runners since 10:00 by me: reboot";
    let mut r = reap("flow-pause").ended("stopped");
    r.s.on("agent-hold check runners --no-caller", 1, held, "");
    r.settle(&far(r#","from":"human","fix_tries":"1""#));
    r.one("agent-queue move t queued --end stopped --cause paused --if running");
    r.one("the fleet is paused (runners since 10:00 by me: reboot); requeued");
    r.none("agent-queue start");
    r.none("tries=");
    drop(r);
    // The dispatch hold is a pause too.
    let mut r = reap("flow-pause-dispatch").ended("stopped");
    let held = held.replace("runners", "dispatch");
    r.s.on("agent-hold check dispatch", 1, &held, "");
    r.settle(&far(""));
    r.one("agent-queue move t queued --end stopped --cause paused --if running");
    drop(r);
    let held = "held: runners since 10:00 by me: reboot";
    // NEGATIVE CONTROL: a run with an end of its own failed, pause or not, and a check that failed is no pause.
    let mut r = reap("flow-pause-own").ended("timeout");
    r.s.on("agent-hold check runners --no-caller", 1, held, "");
    r.settle(&far(""));
    r.one("agent-queue move t done --status failed --end timeout");
    drop(r);
    let mut r = reap("flow-pause-unread").ended("stopped");
    r.s.on("agent-hold check runners", 2, "", "no store");
    r.settle(&far(""));
    r.one("agent-queue move t done --status failed --end stopped");
}

#[test]
fn a_provider_refusal_requeues_up_to_its_bound() {
    let provider = |r: &mut Reap, tries: &str| {
        r.quiet();
        let item = far(&format!(r#","provider_tries":"{tries}""#));
        Settle::new(&mut r.pass, "t", "s1", Some(&item), "provider".into())
            .unwrap()
            .provider_requeue(2)
    };
    let mut r = reap("flow-provider");
    assert!(provider(&mut r, "1"));
    r.one("agent-queue set t provider_tries=2");
    r.one("agent-queue move t queued --end provider --if running");
    r.one("a provider refusal, try 2 of 2: its source waits out the provider hold; requeued");
    drop(r);
    let mut r = reap("flow-provider-none");
    assert!(provider(&mut r, ""));
    r.one("agent-queue set t provider_tries=1");
    drop(r);
    // At the bound the caller fails the item: nothing is moved here.
    let mut r = reap("flow-provider-max");
    assert!(!provider(&mut r, "2"));
    r.none("agent-queue");
    drop(r);
    // A count that was not written moves nothing: the requeue would have no bound.
    let mut r = reap("flow-provider-unset");
    r.s.on("agent-queue set t provider_tries=", 1, "", "locked");
    assert!(provider(&mut r, "1"));
    r.none("agent-queue move");
}

#[test]
fn a_lost_host_requeues_the_item_with_where_its_run_was() {
    let mut r = reap("flow-lost");
    r.settle_lost(&far(r#","oom":"b""#), "far", "oom-killed");
    r.one("agent-queue move t queued --cause lost --if running");
    r.one("lost=far c1 oom=b far");
    r.none("fleet-host-run");
}

#[test]
fn only_an_oom_kill_adds_its_host_to_the_ones_a_pick_skips() {
    let item = it(r#"{"oom":"b a"}"#);
    assert_eq!(oom_hosts(&item, "oom-killed: 1", "c"), "a b c");
    assert_eq!(oom_hosts(&item, "oom-killed", "a"), "a b");
    // NEGATIVE CONTROL
    assert_eq!(oom_hosts(&item, "rebooted", "c"), "");
}

#[test]
fn the_first_open_pr_is_the_one_an_item_of_several_owns() {
    let mut pass = Pass::default();
    for (pr, line) in [
        ("o/r#1", "MERGED abc"),
        ("o/r#2", "OPEN -"),
        ("o/r#3", "OPEN -"),
    ] {
        pass.pr_snap.insert(pr.into(), line.into());
    }
    let item = it(r#"{"pr":"o/r#1 o/r#2 o/r#3"}"#);
    let (pr, view, words) = first_open(&pass, "t", &item, "o/r#1 o/r#2 o/r#3", "").unwrap();
    assert_eq!((pr.as_str(), words[0].as_str()), ("o/r#2", "OPEN"));
    assert_eq!(view.at("pr").text(), "o/r#2");
    assert_eq!(view.at("later_prs").text().trim(), "o/r#3");
    // NEGATIVE CONTROL: the line already read is the one PR's, and none open is no owner.
    assert!(first_open(&pass, "t", &item, "o/r#1", "").is_none());
    assert!(first_open(&pass, "t", &item, "o/r#1", "OPEN -").is_some());
}

#[test]
fn an_item_with_no_session_is_flagged_once_and_never_failed() {
    let flag = "note=no session recorded: nothing watches this item";
    let shown = |r: &Reap, note: &str| {
        r.s.ok(
            "agent-queue show t --json",
            &format!(r#"{{"slug":"t","state":"running","project":"game","note":"{note}"}}"#),
        );
        r.quiet();
    };
    let mut r = reap("flow-sessionless");
    shown(&r, "mine");
    settle_sessionless(&mut r.pass, "t", "").unwrap();
    r.one(flag);
    r.one("; was: mine");
    r.none("agent-queue move");
    drop(r);
    let mut r = reap("flow-sessionless-again");
    shown(&r, "x; no session recorded: nothing watches this item; agent-queue claim it from a session, or close it");
    settle_sessionless(&mut r.pass, "t", "").unwrap();
    r.none("agent-queue set");
    drop(r);
    // An item that just started may not have its session yet: not even read.
    let mut r = reap("flow-sessionless-young");
    r.pass.reap_grace = Some(600);
    let now = fleet_base::clock::utc_z(fleet_base::clock::now());
    settle_sessionless(&mut r.pass, "t", &now).unwrap();
    assert!(r.s.log().is_empty(), "{:?}", r.s.log());
}

#[test]
fn an_item_started_again_during_the_pass_is_left_to_its_new_session() {
    let shown = |r: &Reap| {
        r.s.ok(
            "agent-queue show t --json",
            r#"{"slug":"t","state":"running","agent":"codex","host":"far","sessions":"c1","session":"lab:s1","started":"2026-12-01T10:00:00Z"}"#,
        );
        r.quiet();
    };
    let settle = |r: &mut Reap, sess: &str, started: &str| {
        reap_settle(&mut r.pass, "t", "lab", sess, started, sess, "", "").unwrap();
    };
    for (i, (sess, started)) in [
        ("s0", "2026-12-01T10:00:00Z"),
        ("s1", "2026-12-01T09:00:00Z"),
    ]
    .iter()
    .enumerate()
    {
        let mut r = reap(&format!("flow-restarted-{i}"));
        let mark = r.pass.dir.join("reap-miss/t");
        write(&mark, "1\n");
        shown(&r);
        settle(&mut r, sess, started);
        r.none("agent-queue move");
        r.one("it was started again during this pass");
        assert!(!mark.exists(), "the new run starts with no miss on record");
    }
    // NEGATIVE CONTROL: the run the pass listed is settled, and the item is read twice, not once a helper (ar-9667).
    let mut r = reap("flow-restarted-not").ended("");
    shown(&r);
    settle(&mut r, "s1", "2026-12-01T10:00:00Z");
    r.one("agent-queue move t done --status failed");
    assert_eq!(r.s.count("agent-queue show t"), 2, "{:#?}", r.s.log());
}

#[test]
fn a_first_miss_is_recorded_and_only_a_later_reap_confirms_it() {
    let mut r = reap("flow-miss");
    r.pass.reap_confirm = Some(60);
    r.quiet();
    assert_eq!(reap_confirm(&mut r.pass, "t", "").unwrap(), 1);
    let mark = r.pass.dir.join("reap-miss/t");
    assert!(mark.exists());
    assert_eq!(reap_confirm(&mut r.pass, "t", "").unwrap(), 1);
    write(&mark, "1000\n");
    assert_eq!(reap_confirm(&mut r.pass, "t", "").unwrap(), 0);
}

#[test]
fn claude_is_gone_only_when_a_panel_that_reads_lacks_it() {
    let mut r = reap("flow-gone");
    r.quiet();
    let other = it(r#"{"session_id":"other","target":"lab/s9:1.0"}"#);
    let gone = |p: &mut Pass, sess: &str, agent: &str, started: &str| {
        claude_gone(p, "lab", sess, agent, started, "").unwrap() == 0
    };
    r.pass.reap_panel = Some(vec![other.clone()]);
    assert!(gone(&mut r.pass, "s1", "claude", ""));
    // NEGATIVE CONTROL: on the panel, run by a harness the panel does not list, or recording neither session nor id
    assert!(!gone(&mut r.pass, "s9", "claude", ""));
    assert!(!gone(&mut r.pass, "s1", "codex", ""));
    assert!(!gone(&mut r.pass, "", "claude", ""));
    // just started
    r.pass.reap_grace = Some(600);
    let now = fleet_base::clock::utc_z(fleet_base::clock::now());
    assert!(!gone(&mut r.pass, "s1", "claude", &now));
    // an empty panel cannot tell
    r.pass.reap_panel = Some(vec![]);
    assert!(!gone(&mut r.pass, "s1", "claude", ""));
}

/// handoff_ended on an item in review whose run on worker `far` handed it off, read by two reaps in a row: which of them
/// read it ended, and the closes asked of that worker. `claudes` is the worker's live list, None for no answer; `live`
/// is `0` while its tmux session name is there; `close` is the exit of a close.
struct Peer {
    claudes: Option<&'static str>,
    item: &'static str,
    others: &'static str,
    live: &'static str,
    close: i32,
}

const HANDED: &str = r#","agent":"claude","sessions":"c0 c1","end_reason":"handoff""#;

fn peer(claudes: Option<&'static str>) -> Peer {
    Peer {
        claudes,
        item: HANDED,
        others: "",
        live: "0",
        close: 0,
    }
}

fn peer_handoff(name: &str, p: &Peer) -> ([bool; 2], usize) {
    const STARTED: &str = "2026-12-31T21:00:00Z";
    let mut r = reap(name);
    let item = format!(
        r#"{{"slug":"t","state":"review","host":"far","session":"lab:lane-1","started":"{STARTED}","awaiting":"o/r#1"{}}}"#,
        p.item
    );
    match p.claudes {
        Some(ids) => r.s.ok("host-claudes", ids),
        None => r.s.on("host-claudes", 255, "", ""),
    };
    r.s.ok("agent-queue show", &item)
        .ok("agent-queue list", &format!("{item}\n{}", p.others))
        .on("tmux-close", p.close, "", "");
    r.quiet();
    r.pass.panel_secs = "5".into();
    r.pass.reap_confirm = Some(0);
    let ended = [(); 2].map(|()| {
        handoff_ended(
            &mut r.pass,
            "t",
            "review",
            "lab",
            "lane-1",
            "far",
            p.live,
            STARTED,
        )
        .unwrap()
            == 0
    });
    assert_eq!(r.s.count("tmux-close"), r.s.count("far tmux-close"));
    (ended, r.s.count("tmux-close"))
}

/// ar-11823: #8034 sat a day with no owner, its lane on the peer reused by an idle shell.
#[test]
fn a_peers_handed_off_item_ends_by_its_claude_not_its_session_name() {
    const NO: [bool; 2] = [false, false];
    // Its Claude is gone: ended at the second reap, and the later shell of that name is left open. An earlier Claude of
    // the item is not its run.
    let gone = || peer(Some("x\n"));
    assert_eq!(peer_handoff("peer-gone", &gone()), ([false, true], 0));
    let older = peer(Some("c0\n"));
    assert_eq!(peer_handoff("peer-older", &older), ([false, true], 0));
    // Its Claude idles at the prompt: closed on that worker, and left for the next pass when it will not close.
    let idle = || peer(Some("c1\n"));
    assert_eq!(peer_handoff("peer-idle", &idle()), ([true, true], 2));
    let stuck = Peer { close: 1, ..idle() };
    assert_eq!(peer_handoff("peer-stuck", &stuck), (NO, 2));
    // Another item runs on the lane there: ended, never closed.
    let taken = Peer {
        others: r#"{"slug":"u","state":"running","host":"far","session":"lab:lane-1","started":"2026-12-31T22:00:00Z"}"#,
        ..idle()
    };
    assert_eq!(peer_handoff("peer-taken", &taken), ([true, true], 0));
    // NEGATIVE CONTROL: a worker that does not answer, a run that is no Claude or records none, a review that is no
    // handoff, and a session name that is gone (the rest of the ladder reads that one) are left as they are.
    assert_eq!(peer_handoff("peer-mute", &peer(None)), (NO, 0));
    for (name, item) in [
        (
            "peer-codex",
            r#","agent":"codex","sessions":"c1","end_reason":"handoff""#,
        ),
        ("peer-no-sid", r#","agent":"claude","end_reason":"handoff""#),
        ("peer-review", r#","agent":"claude","sessions":"c1""#),
    ] {
        assert_eq!(
            peer_handoff(name, &Peer { item, ..gone() }),
            (NO, 0),
            "{name}"
        );
    }
    let unnamed = Peer {
        live: "1",
        ..gone()
    };
    assert_eq!(peer_handoff("peer-unnamed", &unnamed), (NO, 0));
}

/// partial_validate_held of partial t, its validate item v1 in state V: whether it is held, and the reap.
fn validate_held(v: &str, st: &str, merged: &str, refused: &str) -> (bool, Reap) {
    let r = reap("flow-partial-validate");
    if !refused.is_empty() {
        r.s.on(refused, 1, "", "no");
    }
    r.s.ok(
        "agent-queue show v1",
        &format!(r#"{{"slug":"v1","state":"{v}"}}"#),
    );
    r.quiet();
    let item = it(r#"{"slug":"t","validate":"v1"}"#);
    let held = partial_validate_held(&r.pass, "t", "s1", &item, st, merged);
    (held, r)
}

#[test]
fn a_partial_its_validate_item_still_lands_waits_in_review_for_it() {
    let (held, r) = validate_held("running", "running", "", "");
    assert!(held);
    r.one("agent-queue move t review --if running");
    r.one("session s1 ended; v1 lands its final landing");
    drop(r);
    let (held, r) = validate_held("queued", "review", "", "");
    assert!(held);
    r.none("agent-queue move");
    drop(r);
    // The item moved on meanwhile: held this pass, and its new run's note is left alone.
    let (held, r) = validate_held("running", "running", "", "agent-queue move");
    assert!(held);
    r.none("note=");
    drop(r);
    // NEGATIVE CONTROL: a validate item that ended holds nothing
    let (held, r) = validate_held("done", "running", "", "");
    assert!(!held);
    r.none("agent-queue move");
}

#[test]
fn a_validate_item_whose_pr_merged_without_it_is_dropped_as_moot() {
    let (held, r) = validate_held("running", "review", "o/r#4", "");
    assert!(!held, "the partial settles by its merge");
    r.one("agent-queue drop v1 --as moot --why its author t's PR o/r#4 merged without its verdict");
    drop(r);
    // One that will not drop still works the PR, so the partial stays.
    let (held, r) = validate_held("running", "review", "o/r#4", "agent-queue drop");
    assert!(held);
    r.none("agent-queue move");
}

/// handoff_ended on this machine of item t, in STATE and session lab:s1, the queue's second read of it and its list as
/// given: its exit, and the closes of its session.
fn own_handoff(state: &str, again: &str, list: &str, close: i32) -> (i32, usize) {
    let mut r = reap("flow-own-handoff");
    r.pass.reap_item.insert("t".into(), it(AWAITS));
    r.s.ok("agent-queue show t", again)
        .ok("agent-queue list", list)
        .on("tmux-close -L lab session s1", close, "", "");
    r.quiet();
    let rc = handoff_ended(
        &mut r.pass,
        "t",
        state,
        "lab",
        "s1",
        "",
        "0",
        "2026-01-01T00:00:00Z",
    );
    (rc.unwrap(), r.s.count("tmux-close"))
}

const AWAITS: &str =
    r#"{"slug":"t","state":"review","session":"lab:s1","awaiting":"o/r#1","end_reason":"handoff"}"#;

#[test]
fn a_handed_off_session_is_closed_only_while_its_item_still_awaits_checks() {
    assert_eq!(own_handoff("review", AWAITS, AWAITS, 0), (0, 1));
    assert_eq!(own_handoff("review", AWAITS, AWAITS, 1), (1, 1));
    // A run is no hand-off, whatever its last one left on the item.
    assert_eq!(own_handoff("running", AWAITS, AWAITS, 0), (1, 0));
    // The item started again since the snapshot: its session is a live run's.
    let again = r#"{"slug":"t","state":"running","session":"lab:s1"}"#;
    assert_eq!(own_handoff("review", again, AWAITS, 0), (1, 0));
    // A list that did not read says nothing about who holds the session.
    assert_eq!(own_handoff("review", AWAITS, "", 0), (1, 0));
    // Another item runs in it: this one is done with it, and it is left open.
    let other =
        r#"{"slug":"u","state":"running","session":"lab:s1","started":"2026-01-02T00:00:00Z"}"#;
    assert_eq!(
        own_handoff("review", AWAITS, &format!("{AWAITS}\n{other}"), 0),
        (0, 0)
    );
}

#[test]
fn an_item_stuck_on_its_pr_is_unstuck_when_the_pr_reads_open() {
    for (line, stays) in [("OPEN -", false), ("CLOSED -", true)] {
        let mut r = reap("flow-unstick").ended("stopped");
        let mark = r.pass.dir.join("stuck/t");
        write(&mark, "1 0\nold\n");
        r.pass.pr_snap.insert("o/r#4".into(), line.into());
        r.s.ok("agent-core forge", "");
        r.settle(&far(r#","pr":"o/r#4""#));
        assert_eq!(mark.exists(), stays, "{line}");
    }
}
