use super::*;
use crate::dispatch_now::Counts;
use crate::pass_health::Step;

fn project_row(name: &str, dispatch: &'static str, focus: Option<&str>) -> ProjectRow {
    ProjectRow {
        profile: "home".into(),
        project: name.into(),
        stage: "prod".into(),
        dispatch: dispatch.into(),
        prio: if focus.is_some() { "focus" } else { "normal" }.into(),
        focus_until: focus.unwrap_or_default().into(),
        ..ProjectRow::default()
    }
}

fn tables(s: &Section) -> Vec<&Table> {
    s.parts
        .iter()
        .filter_map(|p| match p {
            Part::Table(t) => Some(&**t),
            _ => None,
        })
        .collect()
}

fn lines(s: &Section) -> Vec<String> {
    s.parts
        .iter()
        .filter_map(|p| match p {
            Part::Line { runs } => Some(
                runs.iter()
                    .map(|r| r.text.full())
                    .collect::<Vec<_>>()
                    .join(" "),
            ),
            Part::Tiles { tiles } => Some(
                tiles
                    .iter()
                    .flat_map(|t| t.sub.iter())
                    .map(|r| r.text.full())
                    .collect::<Vec<_>>()
                    .join(" "),
            ),
            _ => None,
        })
        .collect()
}

/// The queue's count tiles as `label value`.
fn counts(s: &Section) -> Vec<String> {
    s.parts
        .iter()
        .filter_map(|p| match p {
            Part::Tiles { tiles } => Some(tiles),
            _ => None,
        })
        .flatten()
        .filter(|t| {
            matches!(
                t.label.full(),
                "Ready" | "Held by a gate" | "Waiting on an ask"
            )
        })
        .map(|t| format!("{} {}", t.label.full(), t.value.full()))
        .collect()
}

fn limit(key: &str, now: &str, cap: &str, binding: bool) -> Limit {
    Limit {
        key: key.into(),
        label: Shown::name(key),
        now: Shown::chip(now),
        cap: Shown::chip(cap),
        room: None,
        binding,
        note: Shown::note("heavy 2, light 1"),
    }
}

fn picture() -> DispatchNow {
    DispatchNow {
        last_pass: Some(Pass {
            host: "ctl-hel1".into(),
            epoch: Some(1_000),
            secs: 754,
            outcome: Some("BLOCKED".into()),
            gate: Shown::note("load 5.1 over the 4.0 cap"),
            slowest: Some(Step {
                name: Shown::name("reap sessions"),
                secs: 400,
            }),
            stopped: false,
            started: 0,
            stops_in_row: 0,
            red: false,
            stale: false,
            held: vec![],
        }),
        held: Some(Shown::note("load 5.1 over the 4.0 cap")),
        limits: vec![
            limit("units", "2", "3", false),
            limit("load", "5.1", "4", true),
        ],
        counts: Some(Counts {
            ready: Some(4),
            held: Some(2),
            asks: 1,
        }),
        waiting: vec![Waiting {
            project: "home/held".into(),
            dispatch: "off".into(),
            open: 7,
        }],
        ..DispatchNow::default()
    }
}

#[test]
fn dispatch_now_holds_the_pass_the_hold_the_counts_each_limit_and_the_waiting_projects() {
    let s = now(&picture(), 1_600);
    let h = s.head.as_ref().unwrap();
    assert_eq!(h.name.full(), "Dispatch now");
    assert_eq!(h.tone, Tone::Warn, "a held pass warns");
    let l = lines(&s);
    assert!(l[0].starts_with("BLOCKED ctl-hel1, "), "{l:?}");
    assert!(l[0].ends_with(", 10m ago, ran 12m"), "{l:?}");
    assert_eq!(
        l[1],
        "load 5.1 over the 4.0 cap; slowest step reap sessions 6m"
    );
    assert_eq!(l[2], "load 5.1 over the 4.0 cap");
    assert_eq!(
        counts(&s),
        ["Ready 4", "Held by a gate 2", "Waiting on an ask 1"]
    );
    let t = tables(&s);
    let keys: Vec<_> = t[0].cols.iter().map(|c| c.key).collect();
    assert_eq!(keys, ["limit", "now", "cap", "room", "note"]);
    let marked: Vec<_> = t[0]
        .rows
        .iter()
        .map(|r| r.cells[4].value.as_str())
        .collect();
    assert_eq!(
        marked,
        ["heavy 2, light 1", "binding"],
        "only the binding limit is marked"
    );
    assert_eq!(t[0].rows[1].cells[0].tone, Tone::Warn);
    assert_eq!(t[0].rows[0].cells[3].value, "-", "no room is a dash");
    let w = &t[1].rows[0];
    assert_eq!(w.cells[0].value, "home/held");
    assert_eq!(w.cells[1].tone, Tone::Warn);
    assert_eq!(
        w.cells[2].ctl.as_ref().map(|c| (c.ctl, c.target.as_str())),
        Some((FIND, "home/held"))
    );
}

#[test]
fn a_stop_is_amber_red_with_its_run_and_stale_says_none_ended_since() {
    let mut d = picture();
    let p = d.last_pass.as_mut().unwrap();
    (p.stopped, p.outcome, p.red, p.stops_in_row) = (true, None, true, 3);
    let run0 = |d: &DispatchNow| match &now(d, 1_600).parts[0] {
        Part::Line { runs } => (
            runs[0].text.full().to_string(),
            runs[0].tone,
            runs[1].text.full().to_string(),
        ),
        _ => panic!("a line"),
    };
    let (w, t, says) = run0(&d);
    assert_eq!((w.as_str(), t), ("stopped", Tone::Bad));
    assert!(says.ends_with(", at 12m, 3 in a row"), "{says}");
    let p = d.last_pass.as_mut().unwrap();
    (p.red, p.stale) = (false, true);
    let (_, t, says) = run0(&d);
    assert_eq!(t, Tone::Warn);
    assert!(says.ends_with(", none ended since"), "{says}");
}

#[test]
fn each_failed_source_says_so_and_leaves_the_rest() {
    let d = DispatchNow {
        last_pass: None,
        pass_error: Some(Shown::note("last pass: unreadable")),
        counts: None,
        counts_error: Some(Shown::note("queue: no stats")),
        waiting_error: Some(Shown::note("projects: stats failed")),
        ..picture()
    };
    let s = now(&d, 1_600);
    let l = lines(&s);
    assert!(l.contains(&"last pass: unreadable".to_string()), "{l:?}");
    assert!(l.contains(&"queue: no stats".to_string()), "{l:?}");
    assert!(
        l.contains(&"Not taken now: projects: stats failed".to_string()),
        "{l:?}"
    );
    assert_eq!(tables(&s).len(), 1, "the limits still draw");
    // NEGATIVE CONTROL: no pass and unsent counts are said, never a zero; nothing waits, no table.
    let d = DispatchNow {
        counts: Some(Counts {
            ready: None,
            held: None,
            asks: 0,
        }),
        ..DispatchNow::default()
    };
    let s = now(&d, 1_600);
    let l = lines(&s);
    assert_eq!(l[0], "No dispatch pass is recorded in the dispatch store.");
    assert_eq!(
        counts(&s),
        ["Ready -", "Held by a gate -", "Waiting on an ask 0"]
    );
    assert_eq!(s.head.as_ref().unwrap().tone, Tone::Plain);
    assert_eq!(tables(&s).len(), 1, "only the limits: no waiting table");
}

#[test]
fn the_controls_hold_the_registry_then_each_projects_switch_and_focus() {
    let (a, b) = (
        project_row("demo", "on", None),
        project_row("finance", "off", Some("12-01 14:30")),
    );
    let s = controls(&[&a, &b], 2, None, None, &[2, 8]);
    assert!(matches!(&s.parts[0], Part::Ctl(c) if c.ctl == REGISTRY && c.target == "dispatch"));
    let h = s.head.as_ref().unwrap();
    assert_eq!(
        (h.name.full(), h.count.as_deref()),
        ("Controls", Some("2 projects"))
    );
    let t = tables(&s)[0];
    assert_eq!(
        (t.pre, t.id, t.hint),
        (PROJECTS_PRE, PROJECTS_ID, PROJECTS_HINT)
    );
    let keys: Vec<_> = t.cols.iter().map(|c| c.key).collect();
    assert_eq!(keys, ["project", "stage", "dispatch", "focus"]);
    let flip = |r: &Row| r.cells[2].ctl.as_ref().and_then(|c| c.flip).map(|f| f.to);
    assert_eq!(
        flip(&t.rows[0]),
        Some(false),
        "an on project's click turns it off"
    );
    assert_eq!(flip(&t.rows[1]), Some(true));
    assert_eq!(t.rows[1].cells[2].tone, Tone::Warn);
    let picks = |r: &Row| {
        r.cells[3]
            .ctl
            .as_ref()
            .unwrap()
            .opts
            .iter()
            .map(|o| (o.pick.clone(), o.name.full().to_string(), o.on))
            .collect::<Vec<_>>()
    };
    let p = |pick: &str, name: &str, on: bool| (pick.to_string(), name.to_string(), on);
    assert_eq!(
        picks(&t.rows[0]),
        [
            p("normal", "normal", true),
            p("focus", "focus", false),
            p("focus:2", "focus 2h", false),
            p("focus:8", "focus 8h", false)
        ]
    );
    assert_eq!(
        picks(&t.rows[1])[1],
        p("keep", "focus until 12-01 14:30", true)
    );
    assert_eq!(t.rows[1].cells[3].value, "until 12-01 14:30");
    assert_eq!(t.rows[0].cells[3].value, "-");
}

#[test]
fn a_cut_or_failed_project_list_says_so() {
    let s = controls(&[], 4, None, None, &[]);
    assert_eq!(
        tables(&s)[0].empty.as_ref().unwrap().full(),
        "None of the 4 projects has dispatch off or a focus."
    );
    // NEGATIVE CONTROL: a failed read draws no table and no count, only why.
    let s = controls(&[], 0, Some(&Shown::note("settings: boom")), None, &[]);
    assert!(tables(&s).is_empty());
    assert_eq!(lines(&s), ["Projects: settings: boom"]);
    assert_eq!(s.head.as_ref().unwrap().count, None);
}
