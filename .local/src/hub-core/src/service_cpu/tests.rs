use super::*;

const P2: &str = r#"{"label":"P2","at":"2026-12-07T11:47:00","host":"w","hours":24,"total_cpu_s":583950,"units":{"agent-web.service":{"runs":54,"cpu_s":80564.5,"wall_s":0,"running":false},"fleet-state.service":{"runs":1268,"cpu_s":63311.7,"wall_s":0,"running":false}},"note":"from the LAB doc's table"}"#;
const P91: &str = r#"{"label":"P91","at":"2026-12-21T17:30:00","host":"w","hours":24,"total_cpu_s":1000,"units":{"agent-web.service":{"runs":1,"cpu_s":8640,"wall_s":86400,"running":true},"new.service":{"runs":2,"cpu_s":864,"wall_s":3600,"running":false},"fleet-state.service":{"runs":1268,"cpu_s":63311.7,"wall_s":25000,"running":false}}}"#;

fn runs(lines: &[&str]) -> Vec<Run> {
    // One dir per call: the tests run in parallel and each removes its own.
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let d = std::env::temp_dir().join(format!("svc-cpu-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let p = d.join("cpu.jsonl");
    std::fs::write(&p, lines.join("\n")).unwrap();
    let (r, err) = read(&p);
    assert_eq!(err, None);
    std::fs::remove_dir_all(&d).unwrap();
    r
}

#[test]
fn a_later_run_compares_its_cores_against_the_oldest_run_of_the_same_service() {
    // Written newest first: read sorts by time, so P2 stays the base.
    let r = runs(&[P91, P2]);
    let b = board(&r);
    let web = |run: &str| {
        b.lines
            .iter()
            .find(|l| l.unit == HEAD_UNIT && l.run == run)
            .unwrap()
            .clone()
    };
    // P2 kept no wall clock, so its cores divide by the 24h window: 80564.5 / 86400.
    assert_eq!(web("P2").show("cores"), "0.93");
    assert_eq!(web("P2").show("change"), "base");
    assert_eq!(web("P2").show("wall_h"), "-");
    // P91 ran the whole day: 8640 / 86400 = 0.10 cores, -89% against 0.93.
    assert_eq!(web("P91").show("cores"), "0.10");
    assert_eq!(web("P91").show("change"), "-89%");
    assert_eq!(web("P91").show("runs"), "1*");
    assert_eq!(
        b.head.full(),
        "agent-web.service: 0.93 cores at P2 (2026-12-07), 0.10 at P91 (2026-12-21), -89%"
    );
    // A service that runs briefly and often: the same CPU over 25000 s of wall time is still
    // 0.73 cores of the window, so it reads unchanged against P2, which kept no wall clock.
    let fleet = |run: &str| {
        b.lines
            .iter()
            .find(|l| l.unit == "fleet-state.service" && l.run == run)
            .unwrap()
            .clone()
    };
    assert_eq!(fleet("P2").show("cores"), "0.73");
    assert_eq!(
        (fleet("P91").show("cores"), fleet("P91").show("change")),
        ("0.73".into(), "+0%".into())
    );
    // A service only the newer run has is its own base, never a change against nothing.
    let new = b.lines.iter().find(|l| l.unit == "new.service").unwrap();
    assert_eq!(
        (new.show("cores"), new.show("change")),
        ("0.01".into(), "base".into())
    );
    // Newest run first.
    assert_eq!(b.lines[0].run, "P91");
    // A run's own note only: what Cores counts is COUNTS.
    let notes: Vec<&str> = b.notes.iter().map(|n| n.full()).collect();
    assert_eq!(notes, ["P2: from the LAB doc's table"]);
}

#[test]
fn one_run_says_no_later_run_and_no_file_draws_no_table() {
    let b = board(&runs(&[P2]));
    assert!(
        b.head.full().ends_with("no later run yet"),
        "{}",
        b.head.full()
    );
    assert_eq!(b.table.as_ref().unwrap().total, 2);
    // Negative control: no file is no runs, no error and no table.
    let (r, err) = read(Path::new("/nonexistent/cpu.jsonl"));
    assert!(r.is_empty() && err.is_none());
    assert!(board(&r).table.is_none());
}

#[test]
fn a_bad_line_is_counted_and_the_rest_still_show() {
    let d = std::env::temp_dir().join(format!("svc-cpu-bad-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let p = d.join("cpu.jsonl");
    std::fs::write(&p, format!("{P2}\nnot json\n")).unwrap();
    let (r, err) = read(&p);
    std::fs::remove_dir_all(&d).unwrap();
    assert_eq!(r.len(), 1);
    assert!(err.unwrap().ends_with("1 unreadable lines"));
}

#[test]
fn the_view_filters_by_service_under_its_own_keys() {
    let mut b = board(&runs(&[P2, P91]));
    let all = std::collections::HashMap::from([("uq".to_string(), "unit:agent-web".to_string())]);
    b.view(Keys::of(&all, "u"), 50);
    assert_eq!(b.rows.len(), 2);
    assert!(b.rows.iter().all(|r| r[0] == HEAD_UNIT));
}
