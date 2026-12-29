//! A watch row's level, patience, why line and quarantine cover.

use super::*;

#[test]
fn an_alert_row_files_at_the_trips_level_and_a_word_that_is_no_level_leaves_the_manifests() {
    let s = Scratch::new("triage-alert-level");
    let now = 1_000_000;
    tripped(
        &s,
        "alertmanager-fleet",
        now - 7200,
        "what: quiet\nseverity: high\n",
        "RED x\n",
    );
    let mut r = reds(&s);
    r.alerts = "ConvergenceDrift\tdeskslim-1\t\n".into();
    write(&s.0.join("state/alertmanager-fleet.level"), "normal\n");
    let rows = r.rows(now);
    assert!(
        rows.starts_with("check(alert): ConvergenceDrift deskslim-1 firing\t"),
        "{rows}"
    );
    assert!(
        rows.ends_with("\t#normal\n"),
        "the trip's level, not the manifest's high: {rows}"
    );
    write(&s.0.join("state/alertmanager-fleet.level"), "bogus\n");
    assert!(
        r.rows(now).ends_with("\t#high\n"),
        "a word outside the four is no level"
    );
}

#[test]
fn a_trips_level_sets_the_rows_priority_and_its_manifests_severity_the_patience() {
    let s = Scratch::new("triage-watch-severity");
    let now = 1_000_000;
    // a quoted or commented severity reads as its word; medium is none, so normal
    tripped(&s, "quoted", now - 1000, "severity: \"high\"\n", "boom\n");
    tripped(
        &s,
        "commented",
        now - 1000,
        "severity: 'urgent' # page on-call\n",
        "boom\n",
    );
    tripped(
        &s,
        "med-early",
        now - 1000,
        "severity: medium # normal\n",
        "boom\n",
    );
    tripped(
        &s,
        "med-late",
        now - 4000,
        "severity: medium # normal\n",
        "boom\n",
    );
    // past the patience of a high watch, short of a normal one's
    tripped(&s, "paged", now - 1200, "severity: high\n", "boom\n");
    write(&s.0.join("state/paged.level"), "low\n");
    tripped(&s, "quiet", now - 1200, "severity: normal\n", "boom\n");
    write(&s.0.join("state/quiet.level"), "high\n");
    tripped(&s, "loud", now - 1200, "severity: high\n", "boom\n");
    write(&s.0.join("state/loud.level"), "loud\n");
    let rows = reds(&s).rows(now);
    let pri = |n: &str| {
        rows.lines()
            .find(|l| l.starts_with(&format!("check(watch): {n} tripped since\t")))
            .and_then(|l| l.rsplit('\t').next())
            .map(str::to_string)
    };
    assert_eq!(pri("quoted").as_deref(), Some("#high"));
    assert_eq!(pri("commented").as_deref(), Some("#high"));
    assert_eq!(pri("med-early"), None, "normal's patience is not out");
    assert_eq!(pri("med-late").as_deref(), Some("#normal"));
    assert_eq!(pri("paged").as_deref(), Some("#low"));
    assert_eq!(
        pri("quiet"),
        None,
        "a high level does not shorten a normal watch's patience"
    );
    assert_eq!(
        pri("loud").as_deref(),
        Some("#high"),
        "no level word: the manifest's"
    );
}

#[test]
fn a_watch_rows_why_is_its_first_red_line_normalized_so_a_new_pid_leaves_the_row_as_it_was() {
    let s = Scratch::new("triage-watch-why");
    let now = 1_000_000;
    tripped(
        &s,
        "nightly",
        now - 700,
        "what: nightly is healthy.\nseverity: high\n",
        "TRIP exit 1 (want 0)\nnoise\n\n[2026-10-30T03:00:00] pod web-1234 failed #7 at /var/run/x\n",
    );
    let r = reds(&s);
    let first = r.rows(now);
    assert!(
        first.contains(
            ", why: pod S failed N at P, evidence: watch-companion-loop list --long nightly\t"
        ),
        "{first}"
    );
    write(
        &s.0.join("state/nightly.out"),
        "TRIP exit 1 (want 0)\nnoise\n\n[2026-10-30T03:00:00] pod web-5678 failed #9 at /var/run/x\n",
    );
    assert_eq!(r.rows(now), first);
    // a probe of one OK or RED line a stage names its first RED line, not its last OK one
    write(
        &s.0.join("state/nightly.out"),
        "TRIP exit 1 (want 0)\nOK  release.yml: success on main\nRED steam.yml: failure on main\nRED ios-release.yml: failure on main\nOK  Multi (all) of a tag: no run in 72 h\n",
    );
    let staged = r.rows(now);
    assert!(
        staged.contains(", why: RED steam.yml: failure on main, evidence:"),
        "{staged}"
    );
}

#[test]
fn a_quarantine_covers_only_the_reds_it_was_taken_on_and_ends_at_its_until() {
    let s = Scratch::new("triage-watch-covers");
    let now = 1_000_000;
    tripped(&s, "spend", now - 7200, "what: spend is healthy.\n", "");
    let r = reds(&s);
    let quarantine = |until: i64| {
        write(
            &s.0.join("quarantine/spend.quarantine"),
            &format!("{until} ar-1 {} waits on the provider\n", now - 60),
        )
    };
    let covers = |text: &str| write(&s.0.join("quarantine/spend.quarantine.covers"), text);
    let out = |text: &str| write(&s.0.join("state/spend.out"), text);
    quarantine(now + 3600);
    covers("TRIP exit 1\nRED lazer over budget at 2026-11-20T10:00 (91%)\n");
    // the same red at a new time and share is covered
    out("TRIP exit 1\nRED lazer over budget at 2026-11-21T08:13 (97%)\n");
    assert_eq!(r.rows(now), "");
    // a red it was not taken on is one row, its why that red and the owner
    out("TRIP exit 1\nRED main over budget at 2026-11-21T08:13 (99%)\nRED lazer over budget at 2026-11-21T08:13 (97%)\n");
    let rows = r.rows(now);
    assert!(
        rows.contains(", why: RED main over budget at N-N-NTN:N (N%) (not covered by the quarantine ar-1 holds), evidence:"),
        "{rows}"
    );
    assert_eq!(rows.lines().count(), 1);
    // taken on both, the pair reordered with new times and shares: covered
    covers("RED main over budget at 2026-11-20T10:00 (90%)\nRED lazer over budget at 2026-11-20T10:00 (91%)\n");
    out("RED lazer over budget at 2026-11-22T01:02 (98%)\nRED main over budget at 2026-11-22T01:02 (99%)\n");
    assert_eq!(r.rows(now), "");
    // the same shape on another unit is another red
    covers("RED unit a.service failed\n");
    out("RED unit b.service failed\n");
    let rows = r.rows(now);
    assert!(
        rows.contains(", why: RED unit b.service failed (not covered by the quarantine ar-1 holds), evidence:"),
        "{rows}"
    );
    // covers that name no red, or no covers file, cover whatever is red
    covers("");
    assert_eq!(r.rows(now), "");
    std::fs::remove_file(s.0.join("quarantine/spend.quarantine.covers")).unwrap();
    assert_eq!(r.rows(now), "");
    // past its UNTIL the red files as any other
    quarantine(now - 1);
    let rows = r.rows(now);
    assert!(
        rows.contains(", why: RED unit b.service failed, evidence:"),
        "{rows}"
    );
}

/// A watch held in ERROR since `since`: its probe could not run.
fn errored(s: &Scratch, n: &str, since: i64, severity: &str) {
    tripped(
        s,
        n,
        since,
        &format!("what: no PR waits.\nseverity: {severity}\n"),
        "ERROR probe could not run (gh: command not found, exit 127)\nline 2 of 7\n",
    );
    write(&s.0.join(format!("state/{n}.state")), "ERROR\n");
}

const NOW: i64 = 1_000_000;

/// The two that read ERROR on 2026-12-23 with no row, past a high watch's patience, and one short
/// of a normal watch's.
fn three_errored(s: &Scratch) -> WatchReds {
    errored(s, "pr-blocked", NOW - 700, "high");
    errored(s, "pr-queue-stuck", NOW - 7200, "high");
    errored(s, "young", NOW - 700, "normal");
    reds(s)
}

#[test]
fn a_watch_held_in_error_past_its_patience_files_one_row_of_its_own() {
    let s = Scratch::new("triage-watch-error");
    let r = three_errored(&s);
    let rows = r.rows(NOW);
    assert_eq!(
        rows.lines().count(),
        2,
        "young waits out its patience: {rows}"
    );
    for n in ["pr-blocked", "pr-queue-stuck"] {
        let row: Vec<&str> = rows
            .lines()
            .find(|l| l.starts_with(&format!("check(watch): {n} errored since\t")))
            .unwrap_or_else(|| panic!("no row for {n}: {rows}"))
            .split('\t')
            .collect();
        assert!(
            row[1].starts_with(&format!("check(watch): {n} errored since 19")),
            "{rows}"
        );
        assert!(
            row[1].ends_with(&format!(
                ", expected: its probe runs and reads OK or TRIP, why: ERROR probe could not run (gh: command not found, exit N), evidence: watch-companion-loop list --long {n}"
            )),
            "{rows}"
        );
        assert_eq!(row[2], "#high");
    }
    assert_eq!(
        r.tripped_since("pr-blocked", NOW),
        None,
        "an ERROR is no trip"
    );
}

#[test]
fn an_error_keeps_its_own_row_and_the_trips_open_until_the_probe_reads_again() {
    let s = Scratch::new("triage-watch-error-keys");
    let r = three_errored(&s);
    let keys = r.keys("ERROR");
    for k in [
        "check(watch): pr-blocked errored since",
        "check(watch): pr-blocked tripped since",
        "check(watch): young errored since",
    ] {
        assert!(keys.lines().any(|l| l == k), "{k}: {keys}");
    }
    assert!(!r.keys("TRIP").contains("errored"));
    // read again, the probe trips: the trip's row is filed and the ERROR row is gone
    write(&s.0.join("state/pr-blocked.state"), "TRIP\n");
    let rows = r.rows(NOW);
    assert!(
        rows.lines()
            .any(|l| l.starts_with("check(watch): pr-blocked tripped since\t")),
        "{rows}"
    );
    assert!(!rows.contains("pr-blocked errored"), "{rows}");
    // paused, it files nothing
    write(&s.0.join("watches/pr-queue-stuck.yaml.paused"), "");
    assert!(
        !r.rows(NOW).contains("pr-queue-stuck"),
        "a paused watch files no ERROR row"
    );
}
