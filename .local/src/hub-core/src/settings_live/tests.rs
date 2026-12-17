use super::*;
use std::cell::RefCell;

const NOW: i64 = 1_800_000_000;

fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("hub-live-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn paths(root: &Path) -> Paths {
    for d in ["holds", "watches", "state", "quarantine"] {
        std::fs::create_dir_all(root.join(d)).unwrap();
    }
    Paths {
        holds: root.join("holds"),
        watches: root.join("watches"),
        state: root.join("state"),
        quarantine: root.join("quarantine"),
        stages: root.join("flow.json"),
    }
}

struct Fake {
    json: Result<String, String>,
    ran: RefCell<Vec<String>>,
}

impl Runner for Fake {
    fn run(&self, argv: &[String]) -> Result<String, String> {
        self.ran.borrow_mut().push(argv.join(" "));
        if argv.last().map(String::as_str) == Some("--json") {
            self.json.clone()
        } else {
            Ok("ok".into())
        }
    }
}

const MODE_JSON: &str = r#"{"mode":"quiet","level":"low","by":"hand","part":"day","window":"08:00-22:00",
  "clock_mode":"full","modes":[{"name":"full","level":"high"},{"name":"quiet","level":"low"}]}"#;

fn fake(json: &str) -> Fake {
    Fake {
        json: Ok(json.into()),
        ran: RefCell::new(vec![]),
    }
}

fn mode() -> Mode {
    mode_of(&fake(MODE_JSON))
}

fn hold_file(root: &Path, name: &str, body: &str) {
    std::fs::write(root.join("holds").join(name), body).unwrap();
}

#[test]
fn holds_in_force_are_listed_and_a_hold_past_its_until_is_not() {
    let root = scratch("holds");
    let p = paths(&root);
    hold_file(
        &root,
        "dispatch",
        "kind: resource\nby: human\nsince: 2027-01-14T08:00:00+0000\nuntil: 2099-01-01T00:00:00+0000\nreason: maintenance\n",
    );
    hold_file(
        &root,
        "gone",
        "kind: resource\nby: human\nsince: 2027-01-14T08:00:00+0000\nuntil: 2027-01-14T09:00:00+0000\nreason: old\n",
    );
    hold_file(
        &root,
        "mac-desktop",
        "kind: claim\nby: agent-3\nsince: 2027-01-14T08:00:00+0000\nreason: driving\n",
    );
    let h = holds_of(&p, NOW);
    let names: Vec<&str> = h.rows.iter().map(|r| r.resource.as_str()).collect();
    assert_eq!(names, ["dispatch", "mac-desktop"]);
    let claim = &h.rows[1];
    assert!(!claim.can_release, "a claim is its holder's to release");
    assert!(h.rows[0].can_release);
    assert_eq!(h.hours, HOLD_HOURS);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_stage_hold_is_on_flow_and_out_of_the_holds_list() {
    let root = scratch("stages");
    let p = paths(&root);
    let fixture = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../tests/fixtures/flow/flow.json"
    );
    std::fs::copy(fixture, &p.stages).unwrap();
    hold_file(
        &root,
        "promote",
        "kind: resource\nby: human\nsince: 2027-01-14T08:00:00+0000\nuntil: 2099-01-01T00:00:00+0000\nreason: verify\n",
    );
    hold_file(
        &root,
        "unity",
        "kind: resource\nby: coordinator\nsince: 2027-01-14T08:00:00+0000\nreason: hot\n",
    );
    let live = read_at(&fake(MODE_JSON), &p, NOW);
    let rows: Vec<_> = live
        .holds
        .rows
        .iter()
        .map(|r| r.resource.as_str())
        .collect();
    assert_eq!(rows, ["unity"], "a stage's hold is its switch on Flow");
    assert_eq!(live.holds.on_flow, ["promote"]);
    // Negative control: with no registry to say which holds are stages, every hold stays listed.
    std::fs::remove_file(&p.stages).unwrap();
    let live = read_at(&fake(MODE_JSON), &p, NOW);
    assert_eq!(live.holds.rows.len(), 2);
    assert!(live.holds.on_flow.is_empty());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn an_unreadable_hold_store_is_the_sections_error_not_an_empty_list() {
    let root = scratch("holds-bad");
    let mut p = paths(&root);
    std::fs::write(root.join("notadir"), "x").unwrap();
    p.holds = root.join("notadir");
    let h = holds_of(&p, NOW);
    assert!(h.error.is_some());
    assert!(h.rows.is_empty());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_machine_mode_reads_its_json_and_says_when_a_hand_switch_is_off_the_clock() {
    let m = mode();
    assert_eq!(m.mode, "quiet");
    assert_eq!(m.modes.len(), 2);
    assert!(m.off_clock, "quiet while the clock wants full");
    let on = mode_of(&fake(&MODE_JSON.replace(
        "\"quiet\",\"level\":\"low\",\"by\"",
        "\"full\",\"level\":\"high\",\"by\"",
    )));
    assert!(!on.off_clock);
}

#[test]
fn a_machine_mode_that_cannot_be_read_is_an_error() {
    for f in [
        Fake {
            json: Err("no such file".into()),
            ran: RefCell::new(vec![]),
        },
        fake("not json"),
        fake("{}"),
    ] {
        let m = mode_of(&f);
        assert!(m.error.is_some());
        assert!(m.modes.is_empty());
    }
}

#[test]
fn watches_list_their_pause_and_a_paused_one_keeps_the_state_it_froze_at() {
    let root = scratch("watches");
    let p = paths(&root);
    std::fs::write(
        root.join("watches/a-live.yaml"),
        "name: a-live\nseverity: high\nwhat: checks a\n",
    )
    .unwrap();
    std::fs::write(root.join("state/a-live.state"), "TRIP\n").unwrap();
    std::fs::write(
        root.join("watches/b-off.yaml.paused"),
        "name: b-off\nseverity: low\nsystem: fleet\nwhat: checks b\n",
    )
    .unwrap();
    std::fs::write(root.join("state/b-off.state"), "OK\n").unwrap();
    let w = watches_of(&p, NOW);
    assert_eq!(w.error, None);
    let rows: Vec<(&str, &str, bool)> = w
        .rows
        .iter()
        .map(|r| (r.watch.as_str(), r.state.as_str(), r.paused))
        .collect();
    assert_eq!(rows, [("a-live", "TRIP", false), ("b-off", "OK", true)]);
    assert_eq!((w.tripped, w.paused), (1, 1));
    assert_eq!(w.rows[1].system, "fleet");
    // Only a red, unpaused watch can be quarantined.
    assert_eq!(
        w.rows.iter().map(|r| r.can_quarantine).collect::<Vec<_>>(),
        [true, false]
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn only_an_urgent_trip_with_no_quarantine_counts_as_red_like_sev_hue() {
    let root = scratch("red");
    let p = paths(&root);
    for (n, sev, state) in [
        ("a-urgent", "urgent", "TRIP"),
        ("b-high", "high", "TRIP"),
        ("c-error", "urgent", "ERROR"),
        ("d-parked", "urgent", "TRIP"),
    ] {
        std::fs::write(
            root.join(format!("watches/{n}.yaml")),
            format!("name: {n}\nseverity: {sev}\n"),
        )
        .unwrap();
        std::fs::write(root.join(format!("state/{n}.state")), format!("{state}\n")).unwrap();
    }
    std::fs::write(
        root.join("quarantine/d-parked.quarantine"),
        format!("{} ar-9 {} waits on the vendor\n", NOW + 3600, NOW - 60),
    )
    .unwrap();
    let w = watches_of(&p, NOW);
    let sev_red = w
        .rows
        .iter()
        .filter(|r| {
            r.state == "TRIP"
                && r.quarantine.is_none()
                && crate::alerts::sev_hue(&r.severity) == crate::home::Level::Red
        })
        .count();
    assert_eq!((w.tripped, w.red, sev_red), (4, 1, 1));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_quarantine_in_force_is_read_from_its_file_and_one_past_its_until_is_not() {
    let root = scratch("quarantine");
    let p = paths(&root);
    for n in ["a-red", "b-old", "c-none", "d-bad", "e-ended"] {
        std::fs::write(
            root.join(format!("watches/{n}.yaml")),
            format!("name: {n}\n"),
        )
        .unwrap();
        std::fs::write(root.join(format!("state/{n}.state")), "TRIP\n").unwrap();
    }
    let q = |n: &str, body: &str| {
        std::fs::write(root.join(format!("quarantine/{n}.quarantine")), body).unwrap()
    };
    q(
        "a-red",
        &format!("{} ar-9 {} waits on the vendor fix\n", NOW + 3600, NOW - 60),
    );
    q(
        "b-old",
        &format!("{} ar-9 {} was parked\n", NOW - 1, NOW - 90_000),
    );
    q("d-bad", "soon nobody\n");
    // an ended quarantine is an empty file, so a renewal elsewhere never meets a delete in the store
    q("e-ended", "");
    // the machine-local state dir is not where a quarantine lives: a copy left there is not read
    std::fs::write(
        root.join("state/c-none.quarantine"),
        format!("{} ar-9 {} a stale local copy\n", NOW + 3600, NOW - 60),
    )
    .unwrap();
    let w = watches_of(&p, NOW);
    let got: Vec<(&str, Option<&str>)> = w
        .rows
        .iter()
        .map(|r| {
            (
                r.watch.as_str(),
                r.quarantine.as_ref().map(|q| q.owner.as_str()),
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            ("a-red", Some("ar-9")),
            ("b-old", None),
            ("c-none", None),
            ("d-bad", None),
            ("e-ended", None)
        ]
    );
    assert_eq!(w.quarantined, 1);
    let why = &w.rows[0].quarantine.as_ref().unwrap().why;
    assert_eq!(why.full(), "waits on the vendor fix");
    assert_eq!(w.hours, QUARANTINE_HOURS);
    let _ = std::fs::remove_dir_all(&root);
}

fn red(name: &str) -> WatchRow {
    WatchRow {
        watch: name.into(),
        state: "TRIP".into(),
        can_quarantine: true,
        ..WatchRow::default()
    }
}

#[test]
fn a_quarantine_names_a_red_watch_a_listed_span_and_what_it_waits_on() {
    let w = Watches {
        rows: vec![
            red("disk"),
            WatchRow {
                watch: "calm".into(),
                state: "OK".into(),
                ..WatchRow::default()
            },
            WatchRow {
                watch: "off".into(),
                paused: true,
                ..red("off")
            },
        ],
        ..Watches::default()
    };
    let req = |n: &str, h: u32, why: &str| QuarantineReq {
        watch: n.into(),
        hours: h,
        why_text: why.into(),
    };
    assert_eq!(
        quarantine_argv(&w, &req("disk", 24, "  waits  on the\nvendor "), NOW)
            .unwrap()
            .join("|"),
        format!(
            "watch-companion-loop|quarantine|disk|--owner|human|--until|@{}|--why|waits on the vendor",
            NOW + 24 * 3600
        )
    );
    // Negative controls: no reason, a span not offered, a reason over the cap, a watch that is not
    // red, paused, or not there; a why that is a flag stays one argv element after --why.
    assert!(quarantine_argv(&w, &req("disk", 24, "  "), NOW)
        .unwrap_err()
        .contains("waits on"));
    assert!(quarantine_argv(&w, &req("disk", 5, "x"), NOW).is_err());
    assert!(quarantine_argv(&w, &req("disk", 4, &"x".repeat(REASON_MAX + 1)), NOW).is_err());
    assert!(quarantine_argv(&w, &req("calm", 4, "x"), NOW)
        .unwrap_err()
        .contains("not red"));
    assert!(quarantine_argv(&w, &req("off", 4, "x"), NOW)
        .unwrap_err()
        .contains("paused"));
    assert!(quarantine_argv(&w, &req("../x", 4, "x"), NOW)
        .unwrap_err()
        .contains("not a watch"));
    let flag = quarantine_argv(&w, &req("disk", 4, "--owner root"), NOW).unwrap();
    assert_eq!(flag[flag.len() - 2..], ["--why", "--owner root"]);
}

#[test]
fn an_unquarantine_names_a_watch_with_a_quarantine_in_force() {
    let w = Watches {
        rows: vec![
            WatchRow {
                quarantine: Some(Quarantine::default()),
                ..red("held")
            },
            red("free"),
        ],
        ..Watches::default()
    };
    let req = |n: &str| UnquarantineReq { watch: n.into() };
    assert_eq!(
        unquarantine_argv(&w, &req("held")).unwrap(),
        ["watch-companion-loop", "unquarantine", "held"]
    );
    assert!(unquarantine_argv(&w, &req("free"))
        .unwrap_err()
        .contains("not quarantined"));
    assert!(unquarantine_argv(&w, &req("nope"))
        .unwrap_err()
        .contains("not a watch"));
}

#[test]
fn a_hold_is_for_a_listed_span_or_until_released() {
    let req = |r: &str, h: u32| HoldReq {
        resource: r.into(),
        hours: Some(h),
        reason_text: "  deploy   now ".into(),
        ..HoldReq::default()
    };
    let kept = HoldReq {
        hours: None,
        ..req("intake", 1)
    };
    assert_eq!(
        hold_argv(&kept, NOW).unwrap().join(" "),
        "agent-hold set intake --by human --kind resource --until released -- deploy now"
    );
    let a = hold_argv(&req("dispatch", 4), NOW).unwrap();
    assert_eq!(
        a.join(" "),
        format!(
            "agent-hold set dispatch --by human --kind resource --until @{} -- deploy now",
            NOW + 4 * 3600
        )
    );
    // The reason is one argv element after `--`, so it cannot add a flag, and a leading dash is no flag.
    let flag = HoldReq {
        reason_text: "--by agent".into(),
        ..req("dispatch", 1)
    };
    let a = hold_argv(&flag, NOW).unwrap();
    assert_eq!(a[a.len() - 2..], ["--", "--by agent"]);
    // Any resource name may be held; a flag or a path is no name.
    assert_eq!(
        hold_argv(&req("mac-desktop", 4), NOW).unwrap()[2],
        "mac-desktop"
    );
    assert!(hold_argv(&req("--by", 4), NOW).is_err());
    assert!(hold_argv(&req("../x", 4), NOW).is_err());
    // Negative controls: a span not offered, a reason over the cap.
    assert!(hold_argv(&req("dispatch", 48), NOW).is_err());
    let long = HoldReq {
        reason_text: "x".repeat(REASON_MAX + 1),
        ..req("dispatch", 1)
    };
    assert!(hold_argv(&long, NOW).is_err());
    let blank = HoldReq {
        reason_text: String::new(),
        ..req("dispatch", 1)
    };
    assert_eq!(
        hold_argv(&blank, NOW).unwrap().last().unwrap(),
        DEFAULT_REASON
    );
}

#[test]
fn a_release_names_a_hold_in_force_and_never_a_claim() {
    let h = Holds {
        rows: vec![
            HoldRow {
                resource: "dispatch".into(),
                can_release: true,
                ..HoldRow::default()
            },
            HoldRow {
                resource: "mac-desktop".into(),
                kind: "claim".into(),
                can_release: false,
                ..HoldRow::default()
            },
        ],
        ..Holds::default()
    };
    let rel = |r: &str| release_argv(&h, &ReleaseReq { resource: r.into() });
    assert_eq!(
        rel("dispatch").unwrap(),
        ["agent-hold", "release", "dispatch", "--by", "human"]
    );
    assert!(rel("mac-desktop").unwrap_err().contains("claim"));
    assert!(rel("nothing").unwrap_err().contains("not held"));
    // A name that is a flag is not a hold, so it never reaches agent-hold.
    assert!(rel("--force").is_err());
}

#[test]
fn a_machine_mode_is_one_the_modes_file_lists_or_auto() {
    let req = |m: &str| ModeReq {
        mode: m.into(),
        ..ModeReq::default()
    };
    let m = mode();
    assert_eq!(
        mode_argv(&m, &req("full")).unwrap(),
        ["machine-mode", "full"]
    );
    assert_eq!(
        mode_argv(&m, &req("auto")).unwrap(),
        ["machine-mode", "auto"]
    );
    let undo = |at: &str| ModeReq {
        mode: "undo".into(),
        at: at.into(),
    };
    assert_eq!(
        mode_argv(&m, &undo("1764")).unwrap(),
        ["machine-mode", "undo", "1764"]
    );
    assert!(mode_argv(&m, &undo("1; rm")).is_err());
    assert!(
        mode_argv(&m, &undo("")).is_err(),
        "an Undo names the switch it was shown for"
    );
    let err = mode_argv(&m, &req("turbo")).unwrap_err();
    assert!(err.contains("full, quiet"), "{err}");
    // A verb is not a mode, even if a modes file listed one.
    let mut odd = mode();
    odd.modes.push(ModeRow {
        mode: "hours".into(),
        level: "low".into(),
    });
    assert!(mode_argv(&odd, &req("hours")).is_err());
    assert!(mode_argv(&m, &req("--json")).is_err());
}

#[test]
fn a_watch_pause_names_a_watch_in_the_opposite_state() {
    let w = Watches {
        rows: vec![
            WatchRow {
                watch: "live".into(),
                ..WatchRow::default()
            },
            WatchRow {
                watch: "off".into(),
                paused: true,
                ..WatchRow::default()
            },
        ],
        ..Watches::default()
    };
    let req = |n: &str, p: bool| WatchReq {
        watch: n.into(),
        paused: p,
    };
    assert_eq!(
        watch_argv(&w, &req("live", true)).unwrap(),
        ["watch-companion-loop", "pause", "live"]
    );
    assert_eq!(
        watch_argv(&w, &req("off", false)).unwrap(),
        ["watch-companion-loop", "resume", "off"]
    );
    assert!(watch_argv(&w, &req("live", false))
        .unwrap_err()
        .contains("already"));
    assert!(watch_argv(&w, &req("off", true))
        .unwrap_err()
        .contains("already"));
    assert!(watch_argv(&w, &req("../x", true))
        .unwrap_err()
        .contains("not a watch"));
}

#[test]
fn a_request_with_a_field_it_does_not_know_is_refused() {
    assert!(serde_json::from_str::<ModeReq>(r#"{"mode":"full","force":true}"#).is_err());
    assert!(serde_json::from_str::<WatchReq>(r#"{"name":"a","paused":true}"#).is_ok());
    assert!(serde_json::from_str::<QuarantineReq>(
        r#"{"name":"a","hours":4,"why":"x","owner":"y"}"#
    )
    .is_err());
    assert!(serde_json::from_str::<UnquarantineReq>(r#"{"name":"a","alert":"1"}"#).is_err());
}
