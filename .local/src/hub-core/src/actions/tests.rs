use super::*;
use crate::table::View;

#[test]
fn the_table_filters_by_column_and_chip_and_sorts_by_when() {
    let page = |at, verb: &str, priority: Option<&str>| Action {
        priority: priority.map(str::to_string),
        ..Action::new(at, "notify", verb, "t", "notify")
    };
    let rows = vec![
        page(3, "page", Some("urgent")),
        page(2, "page", Some("low")),
        Action::new(1, "agentctl", "failed", "dream", "runs"),
    ];
    let at = |v: &View| v.apply(&rows).iter().map(|a| a.at).collect::<Vec<_>>();
    assert_eq!(at(&View::new::<Action>("actor:notify", "", "", "")), [3, 2]);
    assert_eq!(at(&View::new::<Action>("-verb:page", "", "", "")), [1]);
    assert_eq!(at(&View::new::<Action>("dream", "", "", "")), [1]);
    assert_eq!(at(&View::new::<Action>("", "loud", "", "")), [3]);
    assert_eq!(at(&View::new::<Action>("", "failed", "", "")), [1]);
    assert_eq!(at(&View::new::<Action>("", "", "when", "asc")), [1, 2, 3]);
}
#[test]
fn a_search_for_an_item_id_finds_the_action_whose_shown_line_dropped_it() {
    let rows = vec![Action::new(
        1,
        "dispatch",
        "landed",
        "(ar-1928) landed #infra",
        "runs",
    )];
    assert_eq!(rows[0].text, "landed", "the page reads its words");
    let found = View::new::<Action>("ar-1928", "", "", "")
        .apply(&rows)
        .len();
    assert_eq!(found, 1, "the search reads the line as written");
}

use jiff::tz::{offset, TimeZone};

const SHEPHERD: &str = "## 2026-10-24 (pass 4)
- buckets: STALLED 1, WORKING 11

## 2026-11-04 15:42 UTC pass
- 15:42 UTC 11-04: DONE 1, LANDED 2, NEEDS 10, STALLED 2, UNCLEAR 1, WORKING 15
- 15:42 UTC 11-04: counts: DONE 1, WORKING 3; load 8.6/24, 65% idle
- 15:42 UTC 11-04: counts: NIGHTLY 1 (unchanged), NEEDS 4, WORKING 28
- 15:42 UTC 11-04: buckets: MAIN 1, NEEDS 5, WORKING 26; load 12.8/24
- 15:42 UTC 11-04: nudged hub dotfiles:2 to wind down: all 5 phases done
- 15:43 UTC 11-04: escalated hub dotfiles:9 ask e7A1M1
- 15:44 UTC 11-04: skipped: hub dotfiles:10 (human on it)
- 15:45 UTC 11-04: marked overdue: agent-26 phase 5/6
- 15:46 UTC 11-04: rundown: what needs me? (rundowns/2026-11-04T1549Z.md)
- 15:47 UTC 11-04: watches tripped: playground-nightly (urgent)
- 15:48 UTC 11-04: agent-55 wound down after #1653 merged
- 15:49 UTC 11-04: agent-53 replied: #1623 red is a stale gate line
- 16:28 UTC 11-04: skipped: escalate NEEDS: hub/dotfiles:11 waiting\tshepherd\t1793809608\tescalate NEEDS: hub/dotfiles:11 waiting: no longer waiting
";

const DISPATCH: &str = r#"{"ts":"2026-11-04T08:28:00-08:00","action":"started","from":"bnb","to":"lab:bnb-agent-1","text":"Premium tier","by":"fleet-dispatch","stage":"dispatch","item":"premium-8","why":"origin=run sonnet on claude"}
{"ts":"2026-11-04T08:31:00-08:00","action":"reaped","from":"-","text":"session dotfiles-agent-3 gone","by":"fleet-dispatch","stage":"dispatch","item":"x","why":"item was running"}
{"ts":"2026-11-04T08:32:00-08:00","action":"skipped","from":"dotfiles","text":"a row","by":"fleet-dispatch","stage":"dispatch","id":"ar-1","why":"gate=load"}
{"ts":"2026-11-04T08:33:00-08:00","action":"item-moved","from":"dotfiles","text":"x","by":"fleet-dispatch","stage":"queue","item":"x","why":"running -> waiting"}
"#;

const NOTIFY: &str = "2026-11-04T08:18:29-08:00\turgent\tSentinel: fleet-liveness\t[fleet-liveness] TRIPPED - exit 1
2026-11-04T08:31:58-08:00\thigh\tSentinel: systemd-user-failed\t[systemd-user-failed] RECOVERED - exit 0
2026-11-04T08:32:00-08:00\tnormal\tSentinel: odd\t[odd] something else
2026-11-04T08:33:00-08:00\thigh\tshepherd\tunhandled 40m: nudge STALLED: a:1
2026-11-04T08:34:00-08:00\tnormal\thold: unity\tHOLD set: gate running
2026-11-04T08:35:00-08:00\tnormal\tgo: unity\tGO batch 1
2026-11-04T08:36:00-08:00\tlow\tpark: agent-4\tparked for pace
2026-11-04T08:37:00-08:00\tnormal\task: dotfiles\tpick one
a continuation line of the message above
";

const AUDIT: &str = r#"{"at":1793810040,"actor":"agent-4","action":"hold.placed","target":"unity","outcome":"ok","via":"cli","to":"gate running"}
{"at":1793810100,"actor":"kblack0610","action":"queue.bumped","target":"fix-x","outcome":"failed: agent-queue: no such item","via":"web","to":{"priority":"high"}}
{"at":1793810160,"actor":"agent-4","action":"session.parked","target":"agent-4","outcome":"ok","via":"cli"}
not json
"#;

const RUNS: &str = r#"{"name":"comms","started":1793810046,"finished":1793810123,"result":"success","exit":"0","outcome":"WORKED","out":[0,0],"err":[0,0]}
{"name":"fleet-dispatch","started":1793808989,"finished":1793809001,"result":"exit-code","exit":"1","outcome":"FAILED","out":[0,0],"err":[0,0]}
{"name":"lab-sync","started":1793809100,"finished":1793809200,"result":"success","exit":"0","outcome":"STALLED","out":[0,0],"err":[0,0]}
not json
"#;

fn utc(s: &str) -> i64 {
    crate::fleet::ts(s).unwrap()
}

fn pst() -> TimeZone {
    TimeZone::fixed(offset(-8))
}

fn verbs(a: &[Action]) -> Vec<&str> {
    a.iter().map(|a| a.verb.as_str()).collect()
}

#[test]
fn shepherd_lines_get_a_verb_each_and_the_counts_line_is_dropped() {
    let a = parse_shepherd(SHEPHERD).0;
    assert_eq!(
        verbs(&a),
        [
            "nudge",
            "escalate",
            "skip",
            "overdue",
            "rundown",
            "watch",
            "wind-down",
            "note",
            "skip"
        ]
    );
    assert!(a.iter().all(|a| a.actor == "shepherd"));
    assert_eq!(a[0].at, utc("2026-11-04T15:42:00Z"));
    assert_eq!(
        a[0].text,
        "nudged hub dotfiles:2 to wind down: all 5 phases done"
    );
}

#[test]
fn a_skip_logged_as_a_raw_ledger_row_keeps_its_last_field() {
    let a = parse_shepherd(SHEPHERD).0;
    let last = a.last().unwrap();
    assert_eq!(last.verb, "skip");
    assert_eq!(
        last.text,
        "escalate NEEDS: hub/dotfiles:11 waiting: no longer waiting"
    );
}

#[test]
fn a_shepherd_entry_after_new_year_takes_the_next_year() {
    let a = parse_shepherd("## 2026-12-31 23:58 UTC pass\n- 00:01 UTC 01-01: nudged a\n").0;
    assert_eq!(a[0].at, utc("2027-01-01T00:01:00Z"));
    assert!(
        parse_shepherd("- 00:01 UTC 01-01: nudged a\n").0.is_empty(),
        "no year yet"
    );
}

#[test]
fn dispatch_steps_come_from_the_record_as_the_dispatch_actor_and_queue_writes_are_left_out() {
    let a = parse_ingest(DISPATCH);
    assert_eq!(verbs(&a), ["start", "reap", "skipped"]);
    assert!(a
        .iter()
        .all(|a| a.actor == "dispatch" && a.source == "ingest"));
    assert_eq!(a[0].at, utc("2026-11-04T16:28:00Z"), "08:28 at UTC-8");
    assert_eq!(
        a[0].text,
        "bnb: premium-8: Premium tier on lab:bnb-agent-1 (origin=run sonnet on claude)"
    );
    assert_eq!(
        a[1].text, "x: session dotfiles-agent-3 gone (item was running)",
        "a missing project (\"-\") is no prefix"
    );
    assert_eq!(a[2].text, "dotfiles: ar-1: a row (gate=load)");
}

#[test]
fn a_bulleted_shepherd_note_drops_its_bullet() {
    let n = parse_shepherd(
        "## 2026-12-06 10:00 UTC pass\n- 10:01 UTC 12-06: - churn: 52 sessions closed\n",
    )
    .0;
    assert_eq!(n[0].text, "churn: 52 sessions closed");
}

#[test]
fn a_notify_ref_is_the_fifth_field_and_a_four_field_row_has_none() {
    let a = parse_notify(
        "2026-11-05T10:00:00-08:00\tnormal\task: x\tSession is free.\ttmux:hub/x-agent-3:1
2026-11-05T10:01:00-08:00\tnormal\task: y\tNo ref here.
",
    )
    .0;
    assert_eq!(a[0].reference.as_deref(), Some("tmux:hub/x-agent-3:1"));
    assert_eq!(
        a[0].text, "x: Session is free.",
        "the ref stays out of the text"
    );
    assert_eq!(a[1].reference, None);
    let json = serde_json::to_string(&a).unwrap();
    assert!(json.contains(r#""ref":"tmux:hub/x-agent-3:1""#), "{json}");
    assert_eq!(
        json.matches(r#""ref""#).count(),
        1,
        "absent, not null: {json}"
    );
}

#[test]
fn notify_titles_name_the_actor_and_keep_the_priority() {
    let a = parse_notify(NOTIFY).0;
    let got: Vec<(&str, &str, &str)> = a
        .iter()
        .map(|a| {
            (
                a.actor.as_str(),
                a.verb.as_str(),
                a.priority.as_deref().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            ("sentinel", "tripped", "urgent"),
            ("sentinel", "recovered", "high"),
            ("sentinel", "page", "normal"),
            ("shepherd", "page", "high"),
            ("ask", "page", "normal"),
        ],
        "hold, go and park pages are the audit log's"
    );
    assert_eq!(a[0].at, utc("2026-11-04T16:18:29Z"));
    assert_eq!(a[0].text, "[fleet-liveness] TRIPPED - exit 1");
    assert_eq!(a[4].text, "dotfiles: pick one");
}

#[test]
fn an_audit_line_names_who_changed_what_and_a_failure_is_under_the_failed_chip() {
    let (a, r) = parse_audit(AUDIT);
    assert_eq!(r.len(), 1, "the line that is not an entry");
    assert_eq!(
        (a[0].actor.as_str(), a[0].verb.as_str(), a[0].text.full()),
        ("agent-4", "hold.placed", "unity: to gate running")
    );
    assert_eq!(
        a[1].text,
        "fix-x: to priority=high (failed: agent-queue: no such item)"
    );
    assert!(a[1].in_state("failed") && !a[0].in_state("failed"));
    assert_eq!(a[2].text, "agent-4");
}

#[test]
fn plain_sentinel_pages_keep_their_verbs() {
    let page = |m: &str| format!("2026-11-05T09:00:00-08:00\thigh\tSentinel: w\t{m}\n");
    let text: String = [
        "A home cluster node is not Ready. Run kubectl --context home-k3s get nodes.",
        "AWS burst runner started.",
        "Home cluster nodes back to normal after 2h.",
        "Home cluster nodes back to normal.",
        "Playground nightly tests failing, for 5d now. Read the failed run.",
        "Agent runners watch cannot check (probe error: metrics fetch failed).",
        "[x] STILL TRIP after 5d - exit 1 (want 0)",
    ]
    .map(page)
    .concat();
    assert_eq!(
        verbs(&parse_notify(&text).0),
        [
            "tripped",
            "tripped",
            "recovered",
            "recovered",
            "page",
            "page",
            "page"
        ]
    );
}

/// A trip of watch `w` at `at`, as `parse_notify` reads it.
fn trip(at: &str, w: &str) -> String {
    format!("{at}\thigh\tSentinel: {w}\t{w} is red. Run the probe.\n")
}

fn fix(slug: &str, red: &str, queued: &str, finished: Option<&str>, outcome: &str) -> Red {
    Red {
        slug: slug.into(),
        red_key: red.into(),
        filed: Some(queued.into()),
        finished: finished.map(String::from),
        result: outcome.into(),
        ..Red::default()
    }
}

#[test]
fn only_a_trip_carries_its_watch_as_the_triage_key() {
    let text = [
        trip("2026-11-05T09:00:00Z", "nightly"),
        "2026-11-05T10:00:00Z\tlow\tSentinel: nightly\tNightly back to normal after 1h.\n".into(),
        "2026-11-05T11:00:00Z\thigh\tshepherd: agent-3\tstalled\n".into(),
    ]
    .concat();
    let keys: Vec<Option<String>> = parse_notify(&text)
        .0
        .iter()
        .map(|a| a.triage.as_ref().map(|t| t.key.clone()))
        .collect();
    assert_eq!(keys, [Some("watch nightly".into()), None, None]);
}

#[test]
fn a_trip_reads_its_route_row_and_the_fix_filed_for_it() {
    // Newest first, as gathered: nightly tripped at 09:00, again at 12:00 while its first fix
    // was in hand, and at 20:00 after that fix merged; gate tripped once, and nothing filed.
    let text = [
        trip("2026-11-05T09:00:00Z", "nightly"),
        trip("2026-11-05T12:00:00Z", "nightly"),
        trip("2026-11-05T20:00:00Z", "nightly"),
        trip("2026-11-05T21:00:00Z", "gate"),
    ]
    .concat();
    let mut a = parse_notify(&text).0;
    a.reverse();
    let first = fix(
        "ar-1",
        "watch nightly",
        "2026-11-05T09:30:00Z",
        Some("2026-11-05T13:00:00Z"),
        "came back",
    );
    let reds = [
        Red {
            pr: Some("Kblack0610-lab/.dotfiles#7".into()),
            pr_url: Some("https://github.com/Kblack0610-lab/.dotfiles/pull/7".into()),
            ..first
        },
        fix(
            "ar-2",
            "watch nightly",
            "2026-11-05T20:20:00Z",
            None,
            "fixing",
        ),
        fix(
            "ar-9",
            "watch other",
            "2026-11-05T21:10:00Z",
            None,
            "fixing",
        ),
    ];
    let routes = crate::reds::parse_routes(
        "watch nightly\tagent\tnightly-fix\t#size/m\nwatch gate\t-\t-\t\n",
    );
    let items = [Item {
        slug: "ar-1".into(),
        from: Some("board:agent-runtime:ar-1".into()),
        ..Item::default()
    }];
    triage(&mut a, Some(&reds), Some(&routes), &items);
    let words: Vec<&str> = a
        .iter()
        .map(|a| a.triage.as_ref().unwrap().word.full())
        .collect();
    assert_eq!(
            words,
            [
                "route -, no fix item",
                "route agent nightly-fix, item ar-2 fixing",
                "route agent nightly-fix, row agent-runtime ar-1, item ar-1 came back, PR Kblack0610-lab/.dotfiles#7",
                "route agent nightly-fix, row agent-runtime ar-1, item ar-1 came back, PR Kblack0610-lab/.dotfiles#7",
            ],
            "a trip while a fix is open is that fix's; a fix queued after the next trip is not this one's"
        );
    let t = a[3].triage.as_ref().unwrap();
    assert_eq!(
        t.pr_url.as_deref(),
        Some("https://github.com/Kblack0610-lab/.dotfiles/pull/7")
    );
    assert_eq!(
        t.item.as_ref().map(Link::href).as_deref(),
        Some("#flow/ar-1")
    );
    let found = View::new::<Action>("ar-1", "", "", "").apply(&a).len();
    assert_eq!(found, 2, "a search for the fix item finds its trips");
}

#[test]
fn an_unread_source_says_so_on_the_line() {
    let mut a = parse_notify(&trip("2026-11-05T09:00:00Z", "nightly")).0;
    triage(&mut a, None, None, &[]);
    assert_eq!(
        a[0].triage.as_ref().unwrap().word,
        "route not read, fix not read"
    );
}

#[test]
fn a_settled_fix_with_no_finish_time_claims_no_later_trip() {
    let mut a = parse_notify(&trip("2026-11-05T20:00:00Z", "nightly")).0;
    let reds = [fix(
        "ar-1",
        "watch nightly",
        "2026-11-05T09:00:00Z",
        None,
        "fixed",
    )];
    triage(&mut a, Some(&reds), Some(&HashMap::new()), &[]);
    assert_eq!(a[0].triage.as_ref().unwrap().word, "route -, no fix item");
}

#[test]
fn an_unjoined_trip_carries_no_triage_in_its_json() {
    let a = parse_notify(&trip("2026-11-05T09:00:00Z", "nightly")).0;
    let json = serde_json::to_value(&a[0]).unwrap();
    assert!(json.get("triage").is_none(), "{json}");
}

#[test]
fn only_failed_and_stalled_runs_are_actions() {
    let (a, bad) = failed_runs(RUNS);
    assert_eq!(verbs(&a), ["failed", "stalled"]);
    assert_eq!(bad, 1);
    assert_eq!(a[0].at, 1793809001);
    assert_eq!(a[0].text, "fleet-dispatch FAILED: result exit-code, exit 1");
}

fn item(slug: &str, from: Option<&str>, queued: &str, finished: Option<&str>) -> Item {
    Item {
        slug: slug.into(),
        project: "dotfiles".into(),
        from: from.map(String::from),
        filed: Some(queued.into()),
        started: Some(queued.into()),
        finished: finished.map(String::from),
        status: finished.map(|_| "ok".into()),
        item_text: "Do the thing\nmore".into(),
        ..Item::default()
    }
}

#[test]
fn queue_items_give_queued_by_source_and_finished_but_not_started() {
    let items = [
        item("a", None, "2026-11-04T10:00:00Z", None),
        item("b", Some("board:dotfiles:x"), "2026-11-04T11:00:00Z", None),
        item(
            "c",
            Some("shepherd"),
            "2026-11-04T12:00:00Z",
            Some("2026-11-04T13:00:00Z"),
        ),
    ];
    let a = from_queue(&items);
    let got: Vec<(&str, &str)> = a
        .iter()
        .map(|a| (a.actor.as_str(), a.verb.as_str()))
        .collect();
    assert_eq!(
        got,
        [
            ("human", "queue"),
            ("board", "queue"),
            ("shepherd", "queue"),
            ("queue", "finish")
        ]
    );
    assert_eq!(a[0].text, "a (dotfiles): Do the thing");
    assert_eq!(a[3].text, "c (dotfiles) ok: Do the thing");
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("hub-core-actions-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn paths(d: &std::path::Path) -> Paths {
    Paths {
        shepherd_log: d.join("shepherd.md"),
        notify_log: d.join("notify"),
        runs: d.join("runs.jsonl"),
        ingest: d.join("ingest.jsonl"),
        audit: d.join("audit.jsonl"),
    }
}

#[test]
fn intake_steps_carry_their_writer_and_why_and_row_and_queue_writes_are_left_out() {
    let rec = r#"{"ts":"2026-11-09T20:49:29-08:00","action":"moved","from":"outbox","to":"apo","lane":"","text":"bigger text","by":"inbox-triage","stage":"intake","why":"model: names the dialog"}
{"ts":"2026-11-09T20:49:30-08:00","action":"filed","from":"apo","to":"apo","lane":"agent","text":"bigger text","id":"apo-128","row":"feat(ui): larger text","by":"inbox-triage","stage":"intake","why":"model: names the dialog"}
{"ts":"2026-11-09T20:50:00-08:00","action":"left","from":"outbox","to":"","lane":"","text":"a thought","stage":"intake","why":"not a task"}
{"ts":"2026-11-09T20:51:00-08:00","action":"added","from":"outbox","to":"","lane":"","text":"a capture","by":"dd2bc7aa","stage":"intake"}
{"ts":"2026-11-09T20:51:00-08:00","action":"added","from":"apo","to":"","lane":"agent","text":"a row","by":"dd2bc7aa","stage":"backlog"}
{"ts":"2026-11-09T20:52:00-08:00","action":"item-added","from":"apo","to":"running","text":"an item","stage":"queue"}
{"ts":"2026-11-09T20:53:00-08:00","action":"sweep","from":"outbox","to":"","lane":"","text":"inbox sweep","by":"inbox-triage","stage":"intake","why":"moved 1 from the outbox, filed 1"}
not json"#;
    let a = parse_ingest(rec);
    let got: Vec<String> = a
        .iter()
        .map(|a| format!("{} {} {}", a.actor, a.verb, a.text))
        .collect();
    assert_eq!(
            got,
            [
                "inbox-triage moved outbox -> apo: bigger text (why: model: names the dialog)",
                "inbox-triage filed apo apo-128: bigger text => larger text (why: model: names the dialog)",
                "intake left outbox: a thought (why: not a task)",
                "dd2bc7aa added outbox: a capture",
                "inbox-triage sweep outbox: inbox sweep (why: moved 1 from the outbox, filed 1)",
            ]
        );
    assert!(a.iter().all(|a| a.source == "ingest"));
    assert_eq!(a[0].at, 1_794_286_169);
    // Through gather, beside the other ledgers, in the window.
    let d = dir("ingest");
    let p = paths(&d);
    std::fs::write(&p.ingest, rec).unwrap();
    let g = gather(&p, a[2].at, &[]);
    assert_eq!(verbs(&g.actions), ["sweep", "added", "left"]);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_failed_run_rotated_out_of_the_live_ledger_is_still_an_action() {
    let d = dir("rotated");
    let p = paths(&d);
    let run = r#"{"name":"dream","invocation":"x","started":90,"finished":100,"result":"exit-code","exit":"1","outcome":"FAILED","out":[0,0],"err":[0,0]}"#;
    std::fs::write(&p.runs, "").unwrap();
    std::fs::write(d.join("runs.jsonl.1"), format!("{run}\n")).unwrap();
    let w = window(&p, 50, &[]);
    assert_eq!(verbs(&w.actions), ["failed"], "{:?}", w.errors);
    assert!(window(&p, 200, &[]).actions.is_empty());
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn the_shepherd_log_reads_every_machines_segments_and_the_old_file() {
    let d = dir("segments");
    let p = paths(&d);
    std::fs::write(
        &p.shepherd_log,
        "## 2027-01-01 00:10 UTC pass\n- 00:10 UTC 01-01: nudged a\n",
    )
    .unwrap();
    let log = Log::at(&p.shepherd_log).unwrap();
    // A machine whose segment has no heading yet: its line takes the year from another's.
    log.append("b", "- 23:50 UTC 12-31: nudged b\n", 1 << 20)
        .unwrap();
    log.append("c", "- 00:20 UTC 01-01: nudged c\n", 1 << 20)
        .unwrap();
    let g = window(&p, 0, &[]);
    assert!(g.errors.is_empty());
    let at: Vec<i64> = g.actions.iter().map(|a| a.at).collect();
    assert_eq!(
        at,
        [
            utc("2027-01-01T00:20:00Z"),
            utc("2027-01-01T00:10:00Z"),
            utc("2026-12-31T23:50:00Z")
        ]
    );
}

#[test]
fn a_missing_ledger_is_empty_and_an_unreadable_one_is_an_error() {
    let d = dir("missing");
    let p = paths(&d);
    std::fs::write(&p.shepherd_log, "").unwrap();
    assert_eq!(gather(&p, 0, &[]), Gathered::default());
    std::fs::create_dir(&p.notify_log).unwrap(); // a dir cannot be read as a file
    let g = gather(&p, 0, &[]);
    assert!(g.actions.is_empty());
    assert_eq!(g.errors.len(), 1, "{:?}", g.errors);
    assert!(g.errors[0].full().contains("notify"));
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn the_digest_counts_per_actor_and_lists_the_headlines_oldest_first() {
    let actions = vec![
        Action::new(
            utc("2026-11-04T16:30:00Z"),
            "agentctl",
            "failed",
            "fleet-dispatch FAILED",
            "runs",
        ),
        Action::new(
            utc("2026-11-04T16:20:00Z"),
            "shepherd",
            "escalate",
            &"x".repeat(200),
            "shepherd-log",
        ),
        Action::new(
            utc("2026-11-04T16:10:00Z"),
            "shepherd",
            "nudge",
            "n",
            "shepherd-log",
        ),
        Action::new(
            utc("2026-11-04T16:05:00Z"),
            "shepherd",
            "nudge",
            "n",
            "shepherd-log",
        ),
    ];
    let g = Gathered {
        counts: counts(&actions),
        actions,
        errors: vec![Shown::note("runs.jsonl: denied")],
        ..Gathered::default()
    };
    let text = digest_in(&g, &pst());
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "agentctl: 1 failed");
    assert_eq!(lines[1], "shepherd: 2 nudge, 1 escalate");
    assert_eq!(
        lines[2],
        format!("- 08:20 shepherd escalate: {}...", "x".repeat(160))
    );
    assert_eq!(lines[3], "- 08:30 agentctl failed: fleet-dispatch FAILED");
    assert_eq!(lines[4], "unread: runs.jsonl: denied");
    assert_eq!(
        digest_in(&Gathered::default(), &pst()),
        "nothing recorded\n"
    );
}

#[test]
fn gather_merges_every_ledger_newest_first_from_the_cutoff() {
    let d = dir("all");
    let p = paths(&d);
    std::fs::write(&p.shepherd_log, SHEPHERD).unwrap();
    std::fs::write(&p.ingest, DISPATCH).unwrap();
    std::fs::write(&p.notify_log, NOTIFY).unwrap();
    std::fs::write(&p.runs, RUNS).unwrap();
    std::fs::write(&p.audit, AUDIT).unwrap();
    let items = [item("a", None, "2026-11-04T16:30:00Z", None)];
    let g = gather(&p, 0, &items);
    assert!(
        g.actions.windows(2).all(|w| w[0].at >= w[1].at),
        "newest first"
    );
    assert_eq!(g.actions[0].actor, "ask", "08:37 local is the newest");
    assert_eq!(g.counts["shepherd"]["skip"], 2);
    assert_eq!(g.counts["dispatch"]["start"], 1);
    assert_eq!(g.counts["sentinel"]["tripped"], 1);
    assert_eq!(g.counts["agentctl"]["failed"], 1);
    assert_eq!(g.counts["human"]["queue"], 1);
    assert_eq!(g.errors.len(), 1, "the bad runs line: {:?}", g.errors);
    let n = g.actions.len();
    assert_eq!(
        n as u64,
        g.counts.values().flat_map(|v| v.values()).sum::<u64>()
    );

    // Same minute in one ledger: the later line is the newer.
    let same: Vec<&str> = g
        .actions
        .iter()
        .filter(|a| a.source == "ingest" || a.source == "shepherd-log")
        .filter(|a| a.at == utc("2026-11-04T16:28:00Z"))
        .map(|a| a.verb.as_str())
        .collect();
    assert_eq!(same, ["start", "skip"], "ties keep the later ledger first");

    let since = utc("2026-11-04T16:28:00Z");
    let late = gather(&p, since, &items);
    assert!(late.actions.iter().all(|a| a.at >= since));
    assert_eq!(
        verbs(&late.actions),
        [
            "page",
            "session.parked",
            "queue.bumped",
            "hold.placed",
            "page",
            "skipped",
            "page",
            "recovered",
            "reap",
            "queue",
            "start",
            "skip"
        ],
        "the FAILED run at 16:16 and the trip at 16:18 are before the cutoff"
    );
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn each_parser_keeps_the_lines_it_cannot_read_as_rejects() {
    let (_, r) = parse_shepherd(SHEPHERD);
    let got: Vec<(&str, &str)> = r
        .iter()
        .map(|r| (r.source.as_str(), r.written.as_str()))
        .collect();
    assert_eq!(got, [("shepherd-log", "- buckets: STALLED 1, WORKING 11")]);
    assert_eq!(r[0].at, utc("2026-10-24T00:00:00Z"), "dated by its heading");
    assert!(
        parse_shepherd("- 00:01 UTC 01-01: nudged a\n").1.is_empty(),
        "no heading, no date"
    );

    let (_, r) = parse_notify(NOTIFY);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].written, "a continuation line of the message above");
    assert_eq!(
        r[0].at,
        utc("2026-11-04T08:37:00-08:00"),
        "dated by the page above it"
    );
    assert!(r[0].reject.full().contains("raw newline"));
}

#[test]
fn clean_ledgers_give_no_rejects() {
    let clean = |t: &str| {
        t.lines()
            .filter(|l| {
                !l.contains("buckets: STALLED 1")
                    && *l != "not a line"
                    && !l.starts_with("a continuation")
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert!(parse_shepherd(&clean(SHEPHERD)).1.is_empty());
    assert!(parse_notify(&clean(NOTIFY)).1.is_empty());
}

#[test]
fn the_window_keeps_every_action_and_gather_caps_them() {
    let d = dir("window");
    let p = paths(&d);
    let lines: String = (0..MAX_ACTIONS + 5)
        .map(|i| {
            format!(
                r#"{{"ts":"2026-11-04T08:{:02}:00-08:00","action":"started","from":"bnb","text":"s{i}","stage":"dispatch"}}"#,
                i % 60
            ) + "\n"
        })
        .collect();
    std::fs::write(&p.ingest, lines).unwrap();
    let w = window(&p, 0, &[]);
    assert_eq!(w.actions.len(), MAX_ACTIONS + 5);
    assert_eq!(gather(&p, 0, &[]).actions.len(), MAX_ACTIONS);
    std::fs::remove_dir_all(&d).unwrap();
}

mod the_page {
    use super::super::page::{cols, page};
    use super::super::*;
    use crate::table::{Row, View};
    use crate::view::{Part, Tone};

    fn act(at: i64, verb: &str) -> Action {
        Action::new(at, "shepherd", verb, "agent-3\tstalled", "shepherd")
    }

    fn table(g: &Gathered) -> crate::view::Table {
        let (rows, sum) = View::default().summary(&g.actions);
        let s = page(g, &rows, sum, 24, 1000);
        s.parts
            .into_iter()
            .find_map(|p| match p {
                Part::Table(t) => Some(*t),
                _ => None,
            })
            .unwrap()
    }

    #[test]
    fn the_columns_are_the_rows_columns() {
        let keys: Vec<&str> = cols().iter().map(|c| c.key).collect();
        assert_eq!(keys, Action::COLUMNS);
        let sent = serde_json::to_value(cols()).unwrap();
        assert_eq!(
            sent[5]["flex"], 20,
            "the web wraps the text column by its flex"
        );
        assert!(sent[0].get("flex").is_none());
    }

    #[test]
    fn a_triaged_trip_reads_trigger_then_triage_and_opens_its_fix() {
        let mut a = act(1, "tripped");
        a.triage = Some(Triage {
            key: "watch w".into(),
            ..Default::default()
        });
        let g = Gathered {
            actions: vec![a.clone()],
            ..Gathered::default()
        };
        let text = |g: &Gathered| table(g).rows.remove(0).cells.remove(5);
        assert_eq!(
            text(&g).value,
            "agent-3 stalled",
            "an unjoined trip shows none"
        );
        a.triage.as_mut().unwrap().word = Shown::note("route agent, item ar-1 fixing");
        a.triage.as_mut().unwrap().pr_url = Some("https://x/pr/9".into());
        let g = Gathered {
            actions: vec![a],
            ..Gathered::default()
        };
        let c = text(&g);
        assert_eq!(
            c.value,
            "agent-3 stalled -> triage: route agent, item ar-1 fixing"
        );
        assert_eq!(c.href.as_deref(), Some("https://x/pr/9"));
    }

    #[test]
    fn what_was_unread_leads_and_an_empty_window_says_its_hours() {
        let g = Gathered {
            errors: vec![Shown::note("dispatch.log: denied")],
            ..Gathered::default()
        };
        let (rows, sum) = View::default().summary(&g.actions);
        let s = page(&g, &rows, sum, 24, 1000);
        assert!(
            matches!(&s.parts[0], Part::Tiles { tiles } if tiles[0].tone == Tone::Warn && tiles[0].sub[0].text.full() == "dispatch.log: denied")
        );
        let t = table(&g);
        assert_eq!(t.empty.unwrap().full(), "Nothing recorded in the last 24h.");
        let g = Gathered {
            actions: vec![act(1, "nudge")],
            ..Gathered::default()
        };
        let (rows, sum) = View::new::<Action>("actor:nobody", "", "", "").summary(&g.actions);
        let s = page(&g, &rows, sum, 24, 1000);
        let Part::Table(t) = &s.parts[0] else {
            panic!()
        };
        assert_eq!(t.empty.as_ref().unwrap().full(), "No action matches.");
    }
}

/// Answers `agent-queue list` by its `--since`, as the CLI does: without one, only today's.
struct Queued;
impl Runner for Queued {
    fn run(&self, argv: &[String]) -> Result<String, String> {
        let args = argv.join(" ");
        assert!(
            args.contains(" list ") && args.contains("--state all"),
            "{args}"
        );
        let day = args.split_once("--since ").map_or("2026-11-05", |(_, d)| d);
        let item = |slug: &str, at: &str| {
            format!(
                r#"{{"slug":"{slug}","project":"p","state":"done","status":"ok","finished":"{at}"}}"#
            )
        };
        let items = [
            ("eve", "2026-11-04T12:00:00Z"),
            ("new", "2026-11-05T12:00:00Z"),
        ];
        let kept = items.iter().filter(|(_, at)| &at[..10] >= day);
        Ok(kept.map(|(s, at)| item(s, at) + "\n").collect())
    }
}

#[test]
fn a_window_that_crosses_midnight_keeps_the_evenings_finished_items() {
    let at = |t: &str| crate::fleet::ts(t).unwrap();
    let slugs = |since: &str| {
        let items = items_since(&Queued, at(since)).unwrap();
        items.into_iter().map(|i| i.slug).collect::<Vec<_>>()
    };
    assert_eq!(slugs("2026-11-04T12:00:00Z"), ["eve", "new"]);
    // NEGATIVE CONTROL: a window that starts today reads no earlier day.
    assert_eq!(slugs("2026-11-05T12:00:00Z"), ["new"]);
}
