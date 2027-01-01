use super::upsert::{self, Closed, State};
use super::upsert_run::{self, Ctx, Stop};
use fleet_base::test_util::calls::Script;

const SPEND: &str = "check(watch): spend tripped since";
const SPEND_CAUSE: &str = "cause:check.watch:spend+tripped+since origin:fleet-bench";

/// One `notes ptask list` line: file, line, the lowercased text, the raw line.
fn listed(state: &str, text: &str, marker: &str) -> String {
    format!(
        "board.md\t1\t{}\t- [{state}] {text} <!-- {marker} -->\n",
        text.to_lowercase()
    )
}

fn ctx(name: &str) -> Ctx {
    let dir = std::env::temp_dir().join(format!("upsert-{}-{name}", std::process::id()));
    Ctx {
        board: "agent-runtime".into(),
        members: String::new(),
        lock: dir.join("board-upsert.lock"),
        // tests run in threads beside tests that spawn children, and a child forked before its
        // exec holds a copy of the lock fd (flock is per open file), so a pass blocks on the
        // flock until that copy closes instead of failing at once; only the held case waits 0
        wait: 5,
    }
}

/// The pass over `rows`, panicking with why it stopped.
fn pass(c: &Ctx, rows: &str) -> (State, Vec<String>) {
    match upsert_run::run(c, rows, &personal) {
        Ok(done) => done,
        Err(Stop::Lock(why) | Stop::Board(why)) => panic!("the pass stopped: {why}"),
    }
}

fn personal() -> String {
    "personal".into()
}

fn rm(c: &Ctx) {
    if let Some(d) = c.lock.parent() {
        let _ = std::fs::remove_dir_all(d);
    }
}

#[test]
fn a_row_line_splits_as_bash_read_does() {
    let f = |l: &str| upsert_run::fields(l);
    assert_eq!(f("k\tt\t#high"), ["k", "t", "#high", "", ""]);
    assert_eq!(
        f("k\tt\t#high\tagent\tm\x1et\x1fn\x1eu"),
        ["k", "t", "#high", "agent", "m\x1et\x1fn\x1eu"]
    );
    // tab is IFS whitespace: an empty route collapses, as `read` gives it
    assert_eq!(f("k\tt\t#high\t\tm"), ["k", "t", "#high", "m", ""]);
}

#[test]
fn a_row_takes_the_reason_of_its_priority() {
    assert_eq!(
        upsert::why("check(alert): a h firing", "#high"),
        "firing-alert"
    );
    assert_eq!(
        upsert::why("check(lesson): guard 0123abcd:", "#low"),
        "upkeep"
    );
    assert_eq!(upsert::why(SPEND, "#high"), "runtime-fault");
    assert_eq!(upsert::why(SPEND, "#normal"), "fault");
    assert_eq!(upsert::why(SPEND, "#low"), "minor-fault");
    // negative control: a priority triage never writes gets none, so the nightly pass judges the row
    assert_eq!(upsert::why(SPEND, "#urgent"), "");
}

#[test]
fn every_reason_it_gives_is_one_of_its_priority_in_priority_reasons_tsv() {
    let tsv = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../.config/inbox-triage/rules/priority-reasons.tsv"
    ))
    .expect("priority-reasons.tsv");
    let of = |why: &str| {
        tsv.lines()
            .find_map(|l| l.strip_prefix(&format!("{why}\t")))
            .map(|r| format!("#{}", r.split('\t').next().unwrap_or("")))
    };
    let keys = [
        "check(watch): w tripped since",
        "check(alert): a h firing",
        "fix(hold): h went red",
        "check(lesson): guard 0123abcd:",
        "fix(runner): r is",
    ];
    for k in keys {
        for p in ["#high", "#normal", "#low"] {
            let why = upsert::why(k, p);
            assert_eq!(of(why).as_deref(), Some(p), "{k} at {p}: {why}");
        }
    }
}

#[test]
fn a_rows_cause_is_the_pair_of_its_marker() {
    let r = upsert::rows(&listed(
        " ",
        "#from/fleet-bench Check(watch): spend tripped since x",
        &format!("id:ar-1 {SPEND_CAUSE}"),
    ));
    assert_eq!(r[0].text, "check(watch): spend tripped since x");
    assert_eq!(r[0].cause, "check.watch:spend+tripped+since");
    assert_eq!(
        (r[0].id().as_deref(), r[0].started()),
        (Some("ar-1"), false)
    );
    // the id is read wherever it stands in the marker, and only a whole one
    let id = |m: &str| upsert::rows(&listed(" ", "x", m))[0].id();
    assert_eq!(id("by:me id:ar-3").as_deref(), Some("ar-3"));
    assert_eq!(id("id:ar-3z"), None);
    // a lone cause with no origin is no cause (notes Cause::of)
    let r = upsert::rows(&listed("/", "x", "id:ar-2 cause:a.b:c"));
    assert_eq!((r[0].cause.as_str(), r[0].started()), ("", true));
}

#[test]
fn a_keys_rows_are_its_causes_else_those_that_record_it_as_a_member() {
    let board = upsert::rows(&format!(
        "{}{}",
        listed(
            " ",
            "fix(x): lead",
            "id:ar-1 cause:fix.x:lead origin:fleet-bench"
        ),
        listed(
            " ",
            "fix(y): own",
            "id:ar-2 cause:fix.y:own origin:fleet-bench"
        )
    ));
    let members = "ar-1\tfix(y): member\n";
    let ids = |k: &str| -> Vec<String> {
        upsert::key_rows(&board, k, members)
            .iter()
            .filter_map(|r| r.id())
            .collect()
    };
    assert_eq!(ids("fix(y): member"), ["ar-1"]);
    assert_eq!(ids("fix(y): own"), ["ar-2"]);
    // negative control: a key no row holds has none
    assert!(ids("fix(z): none").is_empty());
}

#[test]
fn a_group_leads_with_the_member_that_holds_a_row() {
    let board = upsert::rows(&listed(
        " ",
        "fix(y): two",
        "id:ar-2 cause:fix.y:two origin:fleet-bench",
    ));
    let more = "fix(y): two\x1ett\x1ffix(z): three\x1ettt";
    let keys = |closed: &[Closed], b: &[upsert::Row]| -> Vec<String> {
        upsert::lead(b, closed, "", "fix(x): one", "t", more)
            .into_iter()
            .map(|(k, _)| k)
            .collect()
    };
    assert_eq!(
        keys(&[], &board),
        ["fix(y): two", "fix(x): one", "fix(z): three"]
    );
    let shut = [Closed {
        id: "ar-9".into(),
        cause: "fix.z:three".into(),
        origin: "fleet-bench".into(),
    }];
    assert_eq!(
        keys(&shut, &[]),
        ["fix(z): three", "fix(x): one", "fix(y): two"]
    );
    // negative control: no member holds a row, so the first leads
    assert_eq!(
        keys(&[], &[]),
        ["fix(x): one", "fix(y): two", "fix(z): three"]
    );
}

#[test]
fn the_title_is_the_head_and_the_rest_its_detail() {
    let t = "check(watch): x tripped since 1, rest, more";
    assert_eq!(
        upsert::split(
            "check(watch): x tripped since",
            t,
            "check(watch): x tripped since 1"
        ),
        Some((
            "check(watch): x tripped since 1".into(),
            "rest, more".into()
        ))
    );
    // a head notes cut keeps the whole text as its detail
    assert_eq!(
        upsert::split("check(watch): x", t, "check(watch): x tripped"),
        Some(("check(watch): x tripped".into(), t.into()))
    );
    // negative control: a title that lost the key files nothing
    assert_eq!(
        upsert::split("check(watch): x tripped since", t, "check(watch): x"),
        None
    );
}

#[test]
fn a_refusal_names_the_row_by_its_last_marker_id() {
    let err = "nope\nalready open on agent-runtime: - [ ] x <!-- id:ar-5 cause:a.b:c origin:fleet-bench -->\n";
    assert_eq!(upsert::named_row(err).as_deref(), Some("ar-5"));
    let err = "near-duplicate of an open row on agent-runtime: y <!-- size:s id:ar-6 -->";
    assert_eq!(upsert::named_row(err).as_deref(), Some("ar-6"));
    // negative control: a near id is none, and so is a refusal that names no row
    assert_eq!(
        upsert::named_row("already open on agent-runtime: y <!-- id:ar-5z -->"),
        None
    );
    assert_eq!(upsert::named_row("already open on agent-runtime: y"), None);
}

#[test]
fn the_report_is_noop_worked_or_failed_as_bash_said() {
    let (said, v, w) = upsert::report(&State::default(), 2, "", "", "");
    assert_eq!(
        (said[0].as_str(), v, w.as_str()),
        (
            "2 rows due: 0 added, 0 refreshed",
            "NOOP",
            "every row already current"
        )
    );
    let owned = State {
        owned: vec!["k".into()],
        ..State::default()
    };
    assert_eq!(
        upsert::report(&owned, 1, "", "p", "").2,
        "0 added, 0 refreshed, 1 owned already; p"
    );
    let s = State {
        added: 1,
        dropped: 2,
        ..State::default()
    };
    assert_eq!(upsert::report(&s, 1, "x", "", "").1, "WORKED");
    let f = State {
        failed: vec!["a".into(), "b".into()],
        ..State::default()
    };
    let (said, v, w) = upsert::report(&f, 1, "", "", "");
    assert_eq!(
        (said[1].as_str(), v),
        ("board write failed for a;b", "FAILED")
    );
    assert_eq!(w, "board write failed for a;b; 0 added, 0 refreshed");
    assert_eq!(State::parse(&f.to_json()).unwrap(), f);
    // ar-12814: a failed store op turns a pass that wrote rows FAILED, one outcome, the op said last
    let (said, v, w) = upsert::report(&s, 1, "x", "", "triage-human failed (status 1)");
    assert_eq!(
        (said.last().unwrap().as_str(), v),
        ("triage: triage-human failed (status 1)", "FAILED")
    );
    assert_eq!(
        w,
        "triage-human failed (status 1); 1 added, 0 refreshed, 2 twins dropped, x"
    );
    // with a failed board write too, both reasons stay in the one outcome
    let (said, v, w) = upsert::report(&f, 1, "", "", "triage-promote failed (status 1)");
    assert_eq!(said.len(), 3);
    assert_eq!(v, "FAILED");
    assert_eq!(
        w,
        "board write failed for a;b; triage-promote failed (status 1); 0 added, 0 refreshed"
    );
}

#[test]
fn two_open_rows_on_a_key_edit_the_first_and_drop_the_twin_as_its_dup() {
    let c = ctx("twins");
    let s = Script::new();
    s.ok(
        "--owner agent list --all",
        &format!(
            "{}{}",
            listed(
                "/",
                &format!("{SPEND} 2026-11-24, x"),
                &format!("id:ar-31 {SPEND_CAUSE}")
            ),
            listed(
                " ",
                &format!("{SPEND} 2026-11-25, y #low"),
                &format!("id:ar-32 {SPEND_CAUSE}")
            )
        ),
    )
    .ok("agent-runtime list --all", "")
    .on("board --json", 1, "", "")
    .ok("propose", &format!("{SPEND} 2026-11-25\n"))
    .ok(" drop ", "")
    .ok(" edit ", "");
    let rows = format!("{SPEND}\t{SPEND} 2026-11-25, z\t#high\n");
    let (state, _) = pass(&c, &rows);
    assert_eq!((state.edited, state.dropped, state.added), (1, 1, 0));
    assert_eq!(s.count("--owner agent drop ar-32 --dup ar-31"), 1);
    assert_eq!(
        s.count(&format!(
            "--owner agent edit ar-31 --text {SPEND} 2026-11-25 #size/s --detail z"
        )),
        1
    );
    assert_eq!(s.count(" add "), 0);
    rm(&c);
}

#[test]
fn an_add_a_live_item_refuses_is_owned_and_no_failure() {
    let c = ctx("owned");
    let key = "fix(ci): the pr 5902 checks red";
    let s = Script::new();
    s.ok("--owner agent list --all", "")
        .ok("agent-runtime list --all", "")
        .on("board --json", 1, "", "")
        .ok("propose", &format!("{key} since 2026-12-15\n"))
        .on(" add ", 3, "cause:x\tfix-item\trunning\t\n", "");
    let rows = format!("{key}\t{key} since 2026-12-15\t#high\n");
    let (state, said) = pass(&c, &rows);
    assert_eq!(
        (state.owned.clone(), state.failed.len()),
        (vec![key.to_string()], 0)
    );
    assert!(
        said.iter()
            .any(|l| l.contains("live item fix-item owns its cause")),
        "{said:?}"
    );
    assert_eq!(s.count("--why runtime-fault --origin fleet-bench --cause fix.ci:the+pr+5902+checks+red --key fix(ci): the pr 5902 checks red --board-only"), 1);
    drop(s);
    // negative control: a refusal that names no owner and no row is a failed write
    let s = Script::new();
    s.ok("--owner agent list --all", "")
        .ok("agent-runtime list --all", "")
        .on("board --json", 1, "", "")
        .ok("propose", &format!("{key} since 2026-12-15\n"))
        .on(" add ", 3, "", "refused\n");
    let (state, _) = pass(&c, &rows);
    assert_eq!(state.failed, [key]);
    drop(s);
    rm(&c);
}

#[test]
fn a_cause_red_again_reopens_its_closed_row_but_an_alarm_below_high_files_anew() {
    let c = ctx("reopen");
    let feed = |cause: &str| {
        format!(
            r#"{{"rows":[],"done":[{{"project":"agent-runtime","owner":"agent","profile":"personal","id":"ar-7","closed":"2026-12-01","marker":"id:ar-7 {cause}"}}]}}"#
        )
    };
    let s = Script::new();
    s.ok("--owner agent list --all", "")
        .ok("agent-runtime list --all", "")
        .ok(
            "board --json",
            &feed("cause:fix.runner:gc+is origin:fleet-bench"),
        )
        .ok("propose", "fix(runner): gc is\n")
        .ok(" reopen ", "")
        .ok(" edit ", "");
    let (state, _) = pass(&c, "fix(runner): gc is\tfix(runner): gc is\t#normal\n");
    assert_eq!((state.reopened, state.added), (1, 0));
    assert_eq!(
        s.count("reopen ar-7 --why fleet-bench: fix(runner): gc is red again --drop-hold"),
        1
    );
    assert_eq!(
        s.count("--owner agent edit ar-7 --text fix(runner): gc is #size/s"),
        1
    );
    drop(s);
    // negative control: a watch below #high is never reopened, since a reopen skips the intake gate (ar-10988)
    let s = Script::new();
    s.ok("--owner agent list --all", "")
        .ok("agent-runtime list --all", "")
        .ok("board --json", &feed(SPEND_CAUSE))
        .ok("propose", &format!("{SPEND} 1\n"))
        .on(" add ", 6, "", "");
    let (state, _) = pass(&c, &format!("{SPEND}\t{SPEND} 1\t#normal\n"));
    assert_eq!((state.reopened, state.capped), (0, 1));
    assert_eq!(s.count(" reopen "), 0);
    drop(s);
    rm(&c);
}

#[test]
fn a_held_lock_reads_and_writes_nothing() {
    let c = ctx("lock");
    let s = Script::new();
    // negative control first: free, the pass takes the lock and reads the board. It runs first
    // because a timed-out wait leaves its thread blocked on the lock until the holder lets go.
    s.on("--owner agent list --all", 1, "", "");
    assert!(matches!(
        upsert_run::run(&c, "", &personal),
        Err(Stop::Board(_))
    ));
    let other = std::fs::File::create(&c.lock).unwrap();
    other.lock().unwrap();
    let before = s.log().len();
    let held = Ctx {
        wait: 0,
        ..ctx("lock")
    };
    match upsert_run::run(&held, &format!("{SPEND}\tx\t#high\n"), &personal) {
        Err(Stop::Lock(why)) => assert!(why.contains("held for 0s by another filer"), "{why}"),
        _ => panic!("the pass ran under a held lock"),
    }
    assert_eq!(s.log().len(), before, "{:?}", s.log());
    drop(other);
    drop(s);
    rm(&c);
}
