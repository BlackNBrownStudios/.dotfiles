use super::*;
use std::cell::RefCell;

/// The reads a row's tail makes, answered from fixed facts; `calls` records the reads that cost
/// (the transcript and the stores), so a test can say one was not made.
#[derive(Default)]
struct Fake {
    wakes: String,
    stopped: Option<String>,
    edited: String,
    prs: HashMap<String, String>,
    nudged: bool,
    escalated: bool,
    closed: bool,
    critical: Option<String>,
    pr_item: Option<String>,
    queue: String,
    projects: Vec<(&'static str, &'static str)>,
    named: Vec<(&'static str, &'static str)>,
    calls: RefCell<Vec<String>>,
}

impl Fake {
    fn called(&self, what: &str) -> bool {
        self.calls.borrow().iter().any(|c| c == what)
    }
}

impl Reads for Fake {
    fn wakes(&self, _: &Cells) -> String {
        self.calls.borrow_mut().push("wakes".into());
        self.wakes.clone()
    }
    fn stopped(&self, tx: &str, _: &str, _: &str, end: &str) -> Option<String> {
        self.calls.borrow_mut().push(format!("stopped {tx} {end}"));
        self.stopped.clone()
    }
    fn edited(&self, _: &str, _: &str, _: &str) -> String {
        self.calls.borrow_mut().push("edited".into());
        self.edited.clone()
    }
    fn repo_prs(&self, repo: &str) -> String {
        self.prs.get(repo).cloned().unwrap_or_default()
    }
    fn watch_wait(&self, _: &str, text: &str, _: &str) -> String {
        text.to_string()
    }
    fn nudged(&self, _: &str, _: &str) -> bool {
        self.nudged
    }
    fn escalated(&self, _: &str, _: &str) -> bool {
        self.escalated
    }
    fn closed(&self, _: &str) -> bool {
        self.closed
    }
    fn labels(&self, _: &str) -> String {
        "-".into()
    }
    fn critical(&self, _: &str, _: &str, _: &str, _: &str) -> String {
        self.critical.clone().unwrap_or_else(|| "-\t-".into())
    }
    fn pr_item(&self, _: &str, _: &str) -> String {
        self.pr_item.clone().unwrap_or_else(|| "-".into())
    }
    fn queue(&self) -> String {
        self.queue.clone()
    }
    fn project_of(&self, path: &str) -> String {
        self.projects
            .iter()
            .find(|(k, _)| path.contains(k))
            .map_or("", |(_, p)| p)
            .into()
    }
    fn project_named(&self, name: &str) -> Option<String> {
        self.named
            .iter()
            .find(|(k, _)| name.ends_with(k))
            .map(|(_, p)| p.to_string())
    }
    fn quiet_before(&self, _: &str, _: &str, _: &str) -> String {
        "-".into()
    }
}

fn rule() -> Rule {
    Rule {
        idle_min: 10,
        stale_min: 30,
        hung: "hung".into(),
        ended: "ended".into(),
        canary: String::new(),
    }
}

/// A local idle session in a clean checkout, its one plan phase done; a cell it does not name is "-".
const BASE: &str = "host=- idle=60 sid=sid-1 transcript=- started=- now=0 phases=1/1 pdone=1 ptotal=1
    pq=- status=idle plan=1 asks=0 hv=0 bidle=60 g=1 dirty=0 ahead=0 pr=- state=- ci=- inpr=0 red=-
    conflicts=0 ojob= names= landed=- bitem=- wait_on= carried=- dlive= landers=- parkn=0 wend= askids= askfor=
    prs=[] cwd=/w/dot-wt edited= xr=- branch=main fork=- oid=- land_wait= irow=- gd=/w/dot-wt islugs=-
    target=main/dot:1 pane=%1 dsp=-";

/// Every cell set from `BASE`, `over` changed.
fn words(over: &[(&str, &str)]) -> Vec<String> {
    let base: HashMap<&str, &str> = BASE
        .split_whitespace()
        .filter_map(|w| w.split_once('='))
        .collect();
    CELLS
        .iter()
        .map(|k| {
            let v = over
                .iter()
                .find(|(o, _)| o == k)
                .map(|(_, v)| *v)
                .or_else(|| base.get(k).copied())
                .unwrap_or("-");
            format!("{k}={v}")
        })
        .collect()
}

fn tail(r: &Rule) -> Tail<'_> {
    Tail {
        rule: r,
        close_self: "",
        finished: "DONE LANDED",
    }
}

fn held(s: &str) -> String {
    format!("its item {s} is still open with every phase done or queued")
}

#[test]
fn cells_take_every_name_once_and_no_other() {
    let w = words(&[]);
    assert!(Cells::parse(&w).is_ok());
    let missing = w[1..].to_vec();
    assert_eq!(
        Cells::parse(&missing).err().unwrap(),
        format!("cell {} missing", CELLS[0])
    );
    let mut extra = w.clone();
    extra.push("restored=x".into());
    assert_eq!(Cells::parse(&extra).err().unwrap(), "no cell restored");
    let mut twice = w.clone();
    twice.push("idle=1".into());
    assert_eq!(Cells::parse(&twice).err().unwrap(), "cell idle given twice");
    let mut bare = w;
    bare.push("idle".into());
    assert!(Cells::parse(&bare).is_err());
}

#[test]
fn a_value_keeps_its_equals_signs_and_newlines() {
    let w = words(&[("edited", "/a=b\n/c")]);
    let c = Cells::parse(&w).unwrap();
    assert_eq!(c.v("edited"), "/a=b\n/c");
}

#[test]
fn the_transcript_is_read_only_for_an_idle_local_session_or_the_one_asking() {
    let r = rule();
    let f = Fake {
        wakes: "in 5m\t1".into(),
        ..Fake::default()
    };
    let w = words(&[]);
    let v = bucket_step(&Cells::parse(&w).unwrap(), "", &tail(&r), &f);
    assert_eq!((v.wake.as_str(), v.cron.as_str()), ("in 5m", "1"));
    // negative controls: a session idle under FLEET_IDLE_MIN, and a worker's row
    for over in [&[("idle", "3")][..], &[("host", "razer")][..]] {
        let f = Fake::default();
        let w = words(over);
        let v = bucket_step(&Cells::parse(&w).unwrap(), "", &tail(&r), &f);
        assert!(!f.called("wakes"), "{over:?}");
        assert_eq!((v.wake.as_str(), v.cron.as_str()), ("-", "-"));
    }
    // close --self reads its own transcript however briefly it has been idle
    let f = Fake::default();
    let w = words(&[("idle", "3")]);
    let t = Tail {
        close_self: "sid-1",
        ..tail(&r)
    };
    bucket_step(&Cells::parse(&w).unwrap(), "", &t, &f);
    assert!(f.called("wakes"));
}

#[test]
fn the_panels_asks_human_reaches_the_bucket() {
    // hub %1014 slippi, 2026-12-23: idle 4.2h with its item running and a step handed to the human.
    let r = rule();
    let f = Fake::default();
    let b = |asked: &str| {
        let w = words(&[
            ("phases", "-"),
            ("bidle", "252"),
            ("bitem", "own:slippi"),
            ("asked", asked),
        ]);
        bucket_step(&Cells::parse(&w).unwrap(), "", &tail(&r), &f).bucket
    };
    assert!(b("0").starts_with("STALLED "), "{}", b("0"));
    let needs = b("1");
    assert!(
        needs.starts_with("NEEDS its last turn hands you a question or a step ("),
        "{needs}"
    );
}

#[test]
fn a_parked_ask_names_the_humans_later_step_only_when_every_ask_is_parked() {
    let r = rule();
    let f = Fake::default();
    let parked = |n: &str| {
        let w = words(&[("asks", "2"), ("hv", "2"), ("parkn", n)]);
        bucket_step(&Cells::parse(&w).unwrap(), "", &tail(&r), &f).bucket
    };
    assert!(
        parked("2").contains(" pending ask(s) parked for the human's later step"),
        "{}",
        parked("2")
    );
    assert!(!parked("1").contains("parked for"), "{}", parked("1"));
}

#[test]
fn a_turn_stopped_on_its_own_line_is_its_bucket_and_its_minute_joins_the_fact() {
    let r = rule();
    let f = Fake {
        stopped: Some("STALLED API Error 500\t12:04".into()),
        ..Fake::default()
    };
    let w = words(&[("dirty", "2"), ("names", " a b")]);
    let c = Cells::parse(&w).unwrap();
    let v = bucket_step(&c, "", &tail(&r), &f);
    assert_eq!(v.bucket, "STALLED API Error 500");
    assert_eq!(v.stopat, "12:04");
    assert!(f.called("stopped - "));
    assert_eq!(fact_step(&c, &v, &f).fact, "STALLED API Error 500 at 12:04");
    // A worker's stop is read from its end line, never a transcript here.
    let w = words(&[("dirty", "2"), ("host", "razer"), ("wend", "end")]);
    bucket_step(&Cells::parse(&w).unwrap(), "", &tail(&r), &f);
    assert!(f.called("stopped - end"));
    // negative control: a finished session is not read as stopped
    let f = Fake::default();
    let w = words(&[]);
    let v = bucket_step(&Cells::parse(&w).unwrap(), "", &tail(&r), &f);
    assert!(v.fin, "{v:?}");
    assert!(!f.calls.borrow().iter().any(|c| c.starts_with("stopped")));
}

#[test]
fn unlanded_work_elsewhere_holds_a_done_session_and_joins_its_blockers() {
    let r = rule();
    let f = Fake {
        edited: "STALLED unlanded work in /w/other: 1 dirty file(s)".into(),
        ..Fake::default()
    };
    let w = words(&[("edited", "/w/other/x")]);
    let v = bucket_step(&Cells::parse(&w).unwrap(), "", &tail(&r), &f);
    assert!(!v.fin);
    assert_eq!(
        v.bucket,
        "STALLED unlanded work in /w/other: 1 dirty file(s)"
    );
    assert_eq!(v.blk, "unlanded work in /w/other: 1 dirty file(s)");
    // negative controls: nothing edited reads nothing, and a worker's edits are on the worker
    for over in [&[][..], &[("edited", "/w/other/x"), ("host", "razer")][..]] {
        let f = Fake::default();
        let w = words(over);
        bucket_step(&Cells::parse(&w).unwrap(), "", &tail(&r), &f);
        assert!(!f.called("edited"), "{over:?}");
    }
}

/// 2026-12-23: dotfiles-agent-3 sat 5 days on ask CuEDpc: its item read running here, which held the
/// window, and the item left running/ only once the window closed.
#[test]
fn an_item_waiting_on_the_sessions_own_ask_is_named_so_and_no_work_left() {
    let r = rule();
    let blk = |over: &[(&str, &str)], prs: &str| {
        let f = Fake {
            prs: [("o/r".to_string(), prs.to_string())].into(),
            ..Fake::default()
        };
        let mut w = vec![("asks", "1"), ("askids", "A1"), ("bitem", "own:it-1")];
        w.extend(over);
        let q = if prs.is_empty() {
            r#"{"slug":"it-1","state":"running"}"#
        } else {
            r#"{"slug":"it-1","state":"running","pr":"o/r#7"}"#
        };
        bucket_step(&Cells::parse(&words(&w)).unwrap(), q, &tail(&r), &f).blk
    };
    let asked = "open ask A1; its item it-1 waits on ask A1";
    let left = ("phases", "-");
    assert_eq!(
        blk(&[left, ("askfor", "it-1=A1")], ""),
        format!(
            "open ask A1; no plan file and nothing merged; {}",
            &asked[13..]
        )
    );
    assert_eq!(blk(&[("askfor", "it-1=A1")], ""), asked, "every phase done");
    // negative controls: the ask is another item's, and an item whose PR closed unmerged stays failed
    assert!(blk(&[left, ("askfor", "")], "").ends_with("its item it-1 is running here"));
    assert!(blk(&[left, ("askfor", "it-10=A1")], "").ends_with("its item it-1 is running here"));
    let closed = r#"[{"number":7,"state":"CLOSED"}]"#;
    assert!(blk(&[("askfor", "it-1=A1")], closed).contains("its item it-1 failed: "));
    // with phases left too: reap fails it on the closed PR, the ask unread
    assert!(blk(&[left, ("askfor", "it-1=A1")], closed).ends_with("its item it-1 is running here"));
}

/// The window closes on an ask only where reap reads the ask (settle.sh settle_item).
#[test]
fn reap_holds_an_item_on_its_ask_only_with_its_work_unfinished() {
    let store = r#"[{"number":5,"state":"OPEN"},{"number":6,"state":"MERGED"},{"number":7,"state":"CLOSED"}]"#;
    let f = Fake {
        prs: [("o/r".to_string(), store.to_string())].into(),
        ..Fake::default()
    };
    let holds = |fields: &str, over: &[(&str, &str)]| {
        let q = format!(r#"{{"slug":"s","state":"running"{fields}}}"#);
        reap_holds(&Cells::parse(&words(over)).unwrap(), &q, "s", &f)
    };
    let merged = [("branch", "b"), ("state", "MERGED")];
    assert!(holds("", &[]), "no PR");
    assert!(holds(r#","pr":"o/r#5""#, &[]), "an open PR");
    assert!(holds(
        r#","pr":"o/r#6","merged":"abc","partial":"yes""#,
        &[]
    ));
    assert!(
        holds(r#","branch":"other@abc""#, &merged),
        "not this branch's PR"
    );
    // negative controls
    for x in [
        r#","pr":"o/r#6""#,
        r#","pr":"o/r#7""#,
        r#","pr":"o/r#5 o/r#6""#,
        r#","pr":"o/r#8""#,
        r#","open_pr":"o/r#7""#,
        r#","merged":"abc""#,
        r#","report":"/r.md""#,
    ] {
        assert!(!holds(x, &[]), "{x}");
    }
    assert!(!holds(r#","branch":"b@abc""#, &merged), "its branch merged");
    let c = words(&[]);
    assert!(
        !reap_holds(&Cells::parse(&c).unwrap(), "", "s", &f),
        "an item the queue lines do not list"
    );
}

/// 2026-12-08: dotfiles-agent-49's land item read STALLED "every phase done or queued" with its PR
/// #5233 closed unmerged, and close_items_sample could move it done ok (ar-8417).
#[test]
fn item_failed_text_names_an_own_item_whose_recorded_pr_closed_unmerged() {
    let s = "ask-ktwlyo-2026-12-08-answered-take-all";
    let q = [
        format!(r#"{{"slug":"{s}","state":"running","pr":"o/r#5233"}}"#),
        r#"{"slug":"train","state":"running","pr":"o/r#5233 o/r#5100"}"#.into(),
        r#"{"slug":"open","state":"running","open_pr":"o/r#5300"}"#.into(),
        r#"{"slug":"nopr","state":"running"}"#.into(),
        r#"{"slug":"fresh","state":"running","pr":"o/r#5233","open_pr":"o/r#5400"}"#.into(),
        r#"{"slug":"gone","state":"done","pr":"o/r#5233"}"#.into(),
    ]
    .join("\n");
    let store = r#"[{"number":5233,"state":"CLOSED"},{"number":5100,"state":"MERGED"},{"number":5300,"state":"OPEN"}]"#;
    let f = Fake {
        prs: [("o/r".to_string(), store.to_string())].into(),
        ..Fake::default()
    };
    assert_eq!(item_closed_pr(&q, s, &f).as_deref(), Some("o/r#5233"));
    let text = format!(
        "STALLED clean, nothing on the branch, all 1 phases done, {}",
        held(s)
    );
    assert_eq!(
        item_failed_text(&format!("own:{s}"), &q, &text, &f),
        format!("STALLED clean, nothing on the branch, all 1 phases done, its item {s} failed: its PR o/r#5233 closed without merging")
    );
    // negative controls: replaced by a merged PR (a train), an open PR, no PR, a recorded PR the
    // store does not list yet, a done item, an item not the row's own, and a store that cannot answer
    for x in ["train", "open", "nopr", "fresh", "gone"] {
        assert_eq!(
            item_failed_text(&format!("own:{x}"), &q, &held(x), &f),
            held(x),
            "{x}"
        );
    }
    assert_eq!(
        item_failed_text(&format!("moved:{s}"), &q, &held(s), &f),
        held(s)
    );
    let blind = Fake::default();
    assert_eq!(
        item_failed_text(&format!("own:{s}"), &q, &held(s), &blind),
        held(s)
    );
}

#[test]
fn a_held_reason_in_the_bucket_is_reworded_there_and_in_the_blockers() {
    let r = rule();
    let s = "it-1";
    let q = format!(r#"{{"slug":"{s}","state":"running","pr":"o/r#7"}}"#);
    let f = Fake {
        prs: [(
            "o/r".to_string(),
            r#"[{"number":7,"state":"CLOSED"}]"#.to_string(),
        )]
        .into(),
        ..Fake::default()
    };
    // A held own item is STALLED with every phase done (bucket.rs), its reason in both.
    let w = words(&[
        ("bitem", "own:it-1"),
        ("phases", "2/2"),
        ("pdone", "2"),
        ("ptotal", "2"),
        ("plan", "1"),
    ]);
    let v = bucket_step(&Cells::parse(&w).unwrap(), &q, &tail(&r), &f);
    let failed = "its item it-1 failed: its PR o/r#7 closed without merging";
    if v.bucket.contains("its item") || v.blk.contains("its item") {
        assert!(
            !v.bucket.contains(&held(s)) && !v.blk.contains(&held(s)),
            "{v:?}"
        );
        assert!(v.bucket.contains(failed) || v.blk.contains(failed), "{v:?}");
    }
    // The split keeps each half: the text the reword reads is "<blk>\x1f<bucket>".
    assert!(!v.blk.contains('\x1f') && !v.bucket.contains('\x1f'));
}

#[test]
fn an_ask_beside_a_conflict_keys_its_fact_on_the_merge_base() {
    let w = words(&[
        ("pr", "9"),
        ("state", "OPEN"),
        ("branch", "b"),
        ("oid", "0123456789abcdef"),
        ("fork", "fedcba9876543210"),
    ]);
    let v = Verdict {
        bucket: "NEEDS 1 pending ask(s), PR #9 conflicts with the default branch".into(),
        fin: false,
        blk: String::new(),
        stopat: String::new(),
        wake: "-".into(),
        cron: "-".into(),
    };
    let c = Cells::parse(&w).unwrap();
    assert_eq!(
        fact_step(&c, &v, &Fake::default()).fact,
        "NEEDS 1 pending ask(s), PR #9 conflicts with the default branch @b base fedcba987654"
    );
}

#[test]
fn the_fact_carries_the_branch_the_head_or_the_merge_base_and_names_a_sibling_repo() {
    let r = rule();
    let f = Fake::default();
    let v = |bucket: &str| Verdict {
        bucket: bucket.into(),
        fin: false,
        blk: "PR #9 open".into(),
        stopat: String::new(),
        wake: "-".into(),
        cron: "-".into(),
    };
    let w = words(&[
        ("pr", "9"),
        ("state", "OPEN"),
        ("branch", "b"),
        ("oid", "0123456789abcdef"),
        ("fork", "fedcba9876543210"),
    ]);
    let c = Cells::parse(&w).unwrap();
    assert_eq!(
        fact_step(&c, &v("STALLED PR #9 red, carrying on"), &f).fact,
        "STALLED PR #9 red @b@0123456789ab"
    );
    assert_eq!(
        fact_step(
            &c,
            &v("STALLED PR #9 conflicts with the default branch"),
            &f
        )
        .fact,
        "STALLED PR #9 conflicts with the default branch @b base fedcba987654"
    );
    // A sibling repo's PR is named as GitHub cross-references it, in the bucket and the blockers.
    let w = words(&[
        ("pr", "9"),
        ("state", "MERGED"),
        ("branch", "b"),
        ("xr", "o/side"),
    ]);
    let c = Cells::parse(&w).unwrap();
    let x = fact_step(&c, &v("STALLED PR #9 merged"), &f);
    assert_eq!(
        (x.bucket.as_str(), x.blk.as_str()),
        ("STALLED PR o/side#9 merged", "PR o/side#9 open")
    );
    assert_eq!(x.fact, "STALLED PR o/side#9 merged @b");
    // negative control: no PR, no branch or head in the fact
    let w = words(&[]);
    assert_eq!(
        fact_step(&Cells::parse(&w).unwrap(), &v("CHAT"), &f).fact,
        "CHAT"
    );
    let _ = r;
}

#[test]
fn a_close_mark_reads_as_nudged() {
    let w = words(&[]);
    let c = Cells::parse(&w).unwrap();
    let v = Verdict {
        bucket: "DONE".into(),
        fin: true,
        blk: String::new(),
        stopat: String::new(),
        wake: "-".into(),
        cron: "-".into(),
    };
    let fact = |f: &Fake| {
        let x = fact_step(&c, &v, f);
        (x.nudged, x.escalated)
    };
    assert_eq!(fact(&Fake::default()), (false, false));
    assert_eq!(
        fact(&Fake {
            closed: true,
            ..Fake::default()
        }),
        (true, false)
    );
    assert_eq!(
        fact(&Fake {
            nudged: true,
            escalated: true,
            ..Fake::default()
        }),
        (true, true)
    );
}

/// 2026-12-11 hp-victus dotfiles-agent-6 gated a unity-core-playground PR and its landing: line
/// read as a dotfiles wait (ar-9013).
#[test]
fn wait_project_names_the_gate_dirs_project_only_when_it_is_not_the_sessions_own() {
    let f = Fake {
        projects: vec![
            ("/ucp-wt", "unity-core-playground"),
            ("/dot-wt", "dotfiles"),
            ("/tmp", "_unscoped"),
        ],
        ..Fake::default()
    };
    assert_eq!(
        wait_project("/w/ucp-wt/scripts", "/w/dot-wt", "-", &f),
        "unity-core-playground"
    );
    // negative controls: the session's own project, no gate dir, a dir no project owns, the
    // reserved name for a path no project owns
    for dir in ["/w/dot-wt/scripts", "-", "/w/elsewhere", "/tmp/scratch"] {
        assert_eq!(wait_project(dir, "/w/dot-wt", "-", &f), "-", "{dir}");
    }
}

/// 2026-12-16 unity-core sessions ran agent-land on unity-core-playground PRs from their
/// unity-core worktrees, and the landing: line read 'unity-core, 0 PRs in the landing queue'
/// (ar-10111).
#[test]
fn wait_project_names_the_repo_a_gate_lands_in_before_its_dir() {
    let f = Fake {
        projects: vec![
            ("/uc-wt", "unity-core"),
            ("/ucp-wt", "unity-core-playground"),
        ],
        named: vec![
            ("/unity-core-playground", "unity-core-playground"),
            ("/unity-core", "unity-core"),
        ],
        ..Fake::default()
    };
    assert_eq!(
        wait_project("/w/uc-wt", "/w/uc-wt", "O/unity-core-playground", &f),
        "unity-core-playground"
    );
    // the repo wins over the gate's directory; a repo no project names falls back to the directory
    assert_eq!(
        wait_project("/w/ucp-wt", "/w/uc-wt", "O/unity-core", &f),
        "-"
    );
    assert_eq!(
        wait_project("/w/ucp-wt", "/w/uc-wt", "O/unknown", &f),
        "unity-core-playground"
    );
    // no repo is the directory's answer; a worker's gate (no directory) still names its repo's
    assert_eq!(wait_project("/w/uc-wt", "/w/uc-wt", "-", &f), "-");
    assert_eq!(
        wait_project("-", "/w/uc-wt", "O/unity-core-playground", &f),
        "unity-core-playground"
    );
}

#[test]
fn item_priority_is_the_newest_line_of_the_slug() {
    let q = "{\"slug\":\"a\",\"priority\":\"normal\"}\nnot json\n{\"slug\":\"b\"}\n{\"slug\":\"a\",\"priority\":\"urgent\"}";
    assert_eq!(item_priority(q, "a"), "urgent");
    // negative controls: no priority, no such item, no slug
    assert_eq!(item_priority(q, "b"), "-");
    assert_eq!(item_priority(q, "zz"), "-");
    assert_eq!(item_priority(q, "-"), "-");
}

#[test]
fn the_record_has_every_field_in_its_place() {
    let r = rule();
    let f = Fake {
        critical: Some("ar-1\t2".into()),
        pr_item: Some("-".into()),
        queue: "{\"slug\":\"own-1\",\"priority\":\"urgent\"}".into(),
        projects: vec![("/dot-wt", "dotfiles")],
        ..Fake::default()
    };
    let w = words(&[("islugs", "own-1,own-2"), ("qslot", ""), ("iat", "t")]);
    let line = row_tail(&Cells::parse(&w).unwrap(), "", &tail(&r), &f);
    let cols: Vec<&str> = line.split('\t').collect();
    // 76 cells and the literal - of field 14; the critical path fills two.
    assert_eq!(cols.len(), 78, "{line}");
    assert_eq!(cols[0], "DONE");
    assert_eq!((cols[1], cols[2], cols[13]), ("main/dot:1", "sid-1", "-"));
    assert_eq!(cols[18], "1", "fin");
    assert_eq!(cols[50], "dotfiles", "project");
    assert_eq!((cols[62], cols[63]), ("ar-1", "2"), "critical");
    // pit, wait_project, cpri: the critical row's bump is the session's own item's, its priority read from the queue
    assert_eq!((cols[73], cols[74], cols[75]), ("-", "-", "urgent"));
    assert_eq!((cols[76], cols[77]), ("-", "t"));
    // negative control: no critical path, no priority read
    let f = Fake {
        queue: "{\"slug\":\"own-1\",\"priority\":\"urgent\"}".into(),
        ..Fake::default()
    };
    let line = row_tail(&Cells::parse(&w).unwrap(), "", &tail(&r), &f);
    assert_eq!(line.split('\t').nth(75), Some("-"));
}
