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
    for d in ["holds", "watches", "state"] {
        std::fs::create_dir_all(root.join(d)).unwrap();
    }
    Paths {
        holds: root.join("holds"),
        pause: root.join("PAUSED"),
        watches: root.join("watches"),
        state: root.join("state"),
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
  "clock_mode":"full","dispatch_held_by":"","modes":[{"name":"full","level":"high"},{"name":"quiet","level":"low"}]}"#;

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
    assert!(h.dispatch_held);
    let claim = &h.rows[1];
    assert!(!claim.can_release, "a claim is its holder's to release");
    assert!(h.rows[0].can_release);
    assert_eq!(h.hours, HOLD_HOURS);
    // Negative control: with no hold on dispatch the switch reads Hold.
    std::fs::remove_file(root.join("holds/dispatch")).unwrap();
    assert!(!holds_of(&p, NOW).dispatch_held);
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
fn a_pause_reads_its_stamp_and_reason_and_ages_to_a_warning() {
    let root = scratch("pause");
    let p = paths(&root);
    assert!(!pause_of(&p, NOW).paused, "no flag is no pause");
    std::fs::write(&p.pause, "2027-01-15T07:00:00+00:00 deploy window\n").unwrap();
    let t = crate::fleet::ts("2027-01-15T07:00:00+00:00").unwrap();
    let fresh = pause_of(&p, t + 60);
    assert!(fresh.paused);
    assert_eq!(fresh.reason.text(), "deploy window");
    assert_eq!(fresh.level, "ok");
    assert_eq!(pause_of(&p, t + PAUSE_OLD_SECS).level, "warn");
    // A flag whose stamp does not read is shown paused and flagged, never hidden.
    std::fs::write(&p.pause, "garbage\n").unwrap();
    let odd = pause_of(&p, NOW);
    assert!(odd.paused);
    assert_eq!(odd.level, "warn");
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
    let w = watches_of(&p);
    assert_eq!(w.error, None);
    let rows: Vec<(&str, &str, bool)> = w
        .rows
        .iter()
        .map(|r| (r.name.as_str(), r.state.as_str(), r.paused))
        .collect();
    assert_eq!(rows, [("a-live", "TRIP", false), ("b-off", "OK", true)]);
    assert_eq!((w.tripped, w.paused), (1, 1));
    assert_eq!(w.rows[1].system, "fleet");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_hold_is_for_dispatch_for_a_listed_span_and_ends_on_its_own() {
    let req = |r: &str, h: u32| HoldReq {
        resource: r.into(),
        hours: h,
        reason: "  deploy   now ".into(),
    };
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
        reason: "--by agent".into(),
        ..req("dispatch", 1)
    };
    let a = hold_argv(&flag, NOW).unwrap();
    assert_eq!(a[a.len() - 2..], ["--", "--by agent"]);
    // Negative controls: another resource, a span not offered, a reason over the cap.
    assert!(hold_argv(&req("mac-desktop", 4), NOW).is_err());
    assert!(hold_argv(&req("dispatch", 48), NOW).is_err());
    let long = HoldReq {
        reason: "x".repeat(REASON_MAX + 1),
        ..req("dispatch", 1)
    };
    assert!(hold_argv(&long, NOW).is_err());
    let blank = HoldReq {
        reason: String::new(),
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
        ["agent-hold", "release", "dispatch"]
    );
    assert!(rel("mac-desktop").unwrap_err().contains("claim"));
    assert!(rel("nothing").unwrap_err().contains("not held"));
    // A name that is a flag is not a hold, so it never reaches agent-hold.
    assert!(rel("--force").is_err());
}

#[test]
fn a_pause_reason_goes_after_the_dashes_so_a_dash_is_not_a_flag() {
    let a = pause_argv(&PauseReq {
        reason: "--help".into(),
    })
    .unwrap();
    assert_eq!(a, ["agentctl", "pause", "--", "--help"]);
    assert_eq!(resume_argv(), ["agentctl", "resume"]);
}

#[test]
fn a_machine_mode_is_one_the_modes_file_lists_or_auto() {
    let req = |m: &str| ModeReq { mode: m.into() };
    let m = mode();
    assert_eq!(
        mode_argv(&m, &req("full")).unwrap(),
        ["machine-mode", "full"]
    );
    assert_eq!(
        mode_argv(&m, &req("auto")).unwrap(),
        ["machine-mode", "auto"]
    );
    let err = mode_argv(&m, &req("turbo")).unwrap_err();
    assert!(err.contains("full, quiet"), "{err}");
    // A verb is not a mode, even if a modes file listed one.
    let mut odd = mode();
    odd.modes.push(ModeRow {
        name: "hours".into(),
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
                name: "live".into(),
                ..WatchRow::default()
            },
            WatchRow {
                name: "off".into(),
                paused: true,
                ..WatchRow::default()
            },
        ],
        ..Watches::default()
    };
    let req = |n: &str, p: bool| WatchReq {
        name: n.into(),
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
    assert!(
        serde_json::from_str::<HoldReq>(r#"{"resource":"dispatch","hours":1,"by":"x"}"#).is_err()
    );
    assert!(serde_json::from_str::<ModeReq>(r#"{"mode":"full","force":true}"#).is_err());
    assert!(serde_json::from_str::<WatchReq>(r#"{"name":"a","paused":true}"#).is_ok());
}
