use super::*;
use crate::table::View;
use agent_core::board_feed;

const PST: i32 = -8 * 3600;
/// 2026-11-06 22:00 UTC, a Friday.
const AT: i64 = 1_794_002_400;

fn run(ok: Option<bool>, at: i64) -> Run {
    Run {
        at: Some(at),
        ok,
        result: format!("{ok:?}"),
        ..Default::default()
    }
}

fn series(labels: &[(&str, &str)], value: f64) -> Series {
    Series {
        labels: labels
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        value: Some(value),
        points: vec![],
    }
}

#[test]
fn cron_words_are_local_and_a_shape_with_no_wording_stays_the_cron() {
    assert_eq!(cron_words("0 10 * * *", PST), "02:00 daily");
    assert_eq!(cron_words("30 12 * * *", PST), "04:30 daily");
    assert_eq!(cron_words("0 6,18 * * *", 0), "06:00, 18:00 daily");
    assert_eq!(cron_words("7 * * * *", PST), "hourly at :07");
    assert_eq!(cron_words("0 * * * *", PST), "hourly");
    assert_eq!(cron_words("*/15 * * * *", PST), "every 15m");
    assert_eq!(cron_words("0 */6 * * *", PST), "every 6h");
    assert_eq!(cron_words("30 */6 * * *", PST), "30 */6 * * * UTC");
    assert_eq!(cron_words("0 3 1 * *", PST), "0 3 1 * * UTC");
    assert_eq!(cron_words("nonsense", PST), "nonsense UTC");
}

#[test]
fn a_weekly_cron_moves_to_the_local_day() {
    assert_eq!(cron_words("30 13 * * 6", PST), "05:30 Sat");
    // 04:15 Sunday UTC is the evening before on the coast.
    assert_eq!(cron_words("15 4 * * 0", PST), "20:15 Sat");
}

#[test]
fn cron_next_finds_the_next_matching_minute() {
    // 22:00 Friday UTC: the next 10:00 is tomorrow, the next Sunday 04:15 is in 30h15m.
    assert_eq!(cron_next("0 10 * * *", AT), Some(AT + 12 * 3600));
    assert_eq!(cron_next("15 4 * * 0", AT), Some(AT + 30 * 3600 + 15 * 60));
    assert_eq!(cron_next("*/15 * * * *", AT), Some(AT + 15 * 60));
    assert_eq!(cron_next("bad", AT), None);
    // Sunday is 7 as well as 0.
    assert_eq!(cron_next("15 4 * * 7", AT), Some(AT + 30 * 3600 + 15 * 60));
}

#[test]
fn cron_prev_finds_the_last_due_minute_before_now() {
    // AT is 22:00 UTC on a Friday
    assert_eq!(cron_prev("0 10 * * *", AT), Some(AT - 12 * 3600));
    assert_eq!(
        cron_prev("0 22 * * *", AT),
        Some(AT - 86400),
        "now is not before now"
    );
    assert_eq!(cron_prev("0 22 * * *", AT + 30), Some(AT));
    assert_eq!(cron_prev("*/15 * * * *", AT), Some(AT - 15 * 60));
    assert_eq!(cron_prev("bad", AT), None);
}

#[test]
fn cron_next_counts_days_and_months_from_one_and_takes_either_day_field() {
    let at = |y, m, d| {
        use agent_core::day;
        day::between(day::EPOCH, day::new(y, m, d).unwrap()) * 86_400
    };
    // Odd days and January, April...: a */N from zero would land on even days and March.
    assert_eq!(
        cron_next("0 0 */2 * *", at(2026, 11, 1)),
        Some(at(2026, 11, 3))
    );
    assert_eq!(
        cron_next("0 0 1 */3 *", at(2026, 12, 15)),
        Some(at(2027, 1, 1))
    );
    // The 15th, or the next Monday, whichever comes first.
    assert_eq!(
        cron_next("0 0 15 * 1", at(2026, 11, 3)),
        Some(at(2026, 11, 9))
    );
    assert_eq!(
        cron_next("0 0 15 * 1", at(2026, 11, 11)),
        Some(at(2026, 11, 15))
    );
}

#[test]
fn an_hour_step_from_any_start_is_worded_and_names_its_zone() {
    assert_eq!(calendar_words("*-*-* */6:00:00"), "every 6h");
    assert_eq!(calendar_words("*-*-* */2:30"), "every 2h at :30");
    assert_eq!(calendar_words("*-*-* 00/6:17 UTC"), "every 6h at :17 UTC");
    assert_eq!(
        calendar_words("*-*-* 02/6:00 UTC"),
        "every 6h from 02:00 UTC"
    );
    // the control: a step whose first hour is not a number stays as written
    assert_eq!(calendar_words("*-*-* x/6:00"), "*-*-* x/6:00");
}

#[test]
fn calendar_words_read_the_shapes_agentctl_and_systemd_write() {
    assert_eq!(calendar_words("*-*-* 05:00:00"), "05:00 daily");
    assert_eq!(calendar_words("Sat *-*-* 08:00:00"), "08:00 Sat");
    assert_eq!(calendar_words("*-*-* 06,18:45:00"), "06:45, 18:45 daily");
    assert_eq!(calendar_words("hourly"), "hourly");
    assert_eq!(calendar_words("*-*-* *:00:00"), "hourly");
    assert_eq!(calendar_words("*:7/30"), "every 30m");
    assert_eq!(calendar_words("*-*-* *:00,30:00"), "hourly at :00, :30");
    assert_eq!(calendar_words("*-*-* *:00/15:00"), "every 15m");
    assert_eq!(calendar_words("*-*-* 00/6:00:00"), "every 6h");
    // Three shapes that stay as written beside the worded rows.
    assert_eq!(calendar_words("*-*-* 00/6:17"), "every 6h at :17");
    assert_eq!(calendar_words("*-*-* 00/6:17:00"), "every 6h at :17");
    assert_eq!(calendar_words("*-*-* 02/6:00:00"), "every 6h from 02:00");
    assert_eq!(calendar_words("*-*-* 10:00:00 UTC"), "10:00 UTC daily");
    assert_eq!(
        calendar_words("*-*-02 01:30:00"),
        "01:30 monthly on the 2nd"
    );
    assert_eq!(
        calendar_words("*-*-01 03:00:00"),
        "03:00 monthly on the 1st"
    );
    assert_eq!(
        calendar_words("*-*-23 03:00:00"),
        "03:00 monthly on the 23rd"
    );
    assert_eq!(
        calendar_words("*-*-11 03:00:00"),
        "03:00 monthly on the 11th"
    );
    // the controls: a shape with no short wording still stays as written
    assert_eq!(calendar_words("*-12-01 03:00:00"), "*-12-01 03:00:00");
    assert_eq!(calendar_words("Mon *-*-02 03:00:00"), "Mon *-*-02 03:00:00");
    assert_eq!(calendar_words("*-*-40 03:00:00"), "*-*-40 03:00:00");
}

#[test]
fn a_streak_counts_the_same_outcome_and_skips_a_cancelled_run() {
    let reds = [
        run(None, 5),
        run(Some(false), 4),
        run(Some(false), 3),
        run(Some(true), 2),
    ];
    assert_eq!(streak(&reds), (-2, Some(3)));
    assert_eq!(streak(&[run(Some(true), 2), run(Some(true), 1)]), (2, None));
    assert_eq!(streak(&[run(None, 1)]), (0, None));
    assert_eq!(streak(&[]), (0, None));
}

const STATE: &str = r#"{"generated_at":"2026-11-06T21:30:00Z","repos":[
      {"repo":"Org/app","error":"gh: 502","workflows":[
        {"path":".github/workflows/test.yml","name":"Tests","crons":["0 10 * * *"],"purpose":" Every class. ",
         "jobs":[{"id":"report","name":"Report","needs":["play"]},{"id":"plan","name":"Plan","needs":[]},
                 {"id":"play","name":null,"needs":["plan"]},{"id":"lint","name":"Lint","needs":[]}],
         "runs":[
          {"url":"u3","created_at":"2026-11-06T10:00:00Z","status":"in_progress","conclusion":null},
          {"url":"u2","created_at":"2026-11-05T10:00:00Z","ended_at":"2026-11-05T11:00:00Z","status":"completed","conclusion":"failure","failed_jobs":["PlayMode 2"]},
          {"url":"u1","created_at":"2026-11-04T10:00:00Z","ended_at":"2026-11-04T11:00:00Z","status":"completed","conclusion":"success"}]},
        {"path":".github/workflows/pr.yml","name":"PR","crons":[],"jobs":[],"runs":[]}]}]}"#;

#[test]
fn a_ci_row_joins_its_workflow_and_its_finished_runs() {
    let (rows, at, errors) = ci_rows(STATE, AT, PST).unwrap();
    assert_eq!(errors, ["ci app: gh: 502"]);
    assert_eq!(at, fleet::ts("2026-11-06T21:30:00Z"));
    assert_eq!(rows.len(), 1, "a workflow with no cron is not a schedule");
    let r = &rows[0];
    assert_eq!((r.kind.as_str(), r.id.as_str()), (CI, "app / Tests"));
    assert_eq!(r.repo, "app");
    assert_eq!(r.schedule, "02:00 daily");
    assert_eq!(r.purpose, "Every class.");
    assert_eq!(r.inside, "Plan, Lint -> play -> Report");
    assert_eq!(r.before, "cron 0 10 * * * UTC");
    assert_eq!(r.next, Some(AT + 12 * 3600));
    assert_eq!(r.runs.len(), 2, "the run still going has no result");
    assert_eq!(r.result, "failure");
    assert_eq!(r.runs[0].failed, ["PlayMode 2"]);
    assert_eq!(r.runs[0].url, "u2");
    assert_eq!(r.streak, -1);

    // GitHub starts a scheduled run late under load: a 10-minute cron 30 minutes quiet is
    // still on time, 2h quiet is stale.
    let mut late = Schedule {
        last: Some(AT - 1800),
        every: Some(600),
        grace: CI_CRON_LATE_S,
        ..Default::default()
    };
    late.judge(AT);
    assert_eq!(late.state, JobState::Ok);
    late.last = Some(AT - 7200);
    late.judge(AT);
    assert_eq!(late.state, JobState::Stale);
}

#[test]
fn a_failed_run_whose_jobs_are_not_known_yet_still_reads() {
    // schedules-sync writes `failed_jobs: null` until the job archive holds the attempt whole.
    let state = STATE.replace(r#""failed_jobs":["PlayMode 2"]"#, r#""failed_jobs":null"#);
    assert!(state.contains(r#""failed_jobs":null"#));
    let (rows, _, errors) = ci_rows(&state, AT, PST).unwrap();
    assert_eq!(errors, ["ci app: gh: 502"]);
    let r = &rows[0];
    assert_eq!((r.result.as_str(), r.streak), ("failure", -1));
    assert!(r.runs[0].failed.is_empty());
}

#[test]
fn a_state_file_that_is_not_json_is_an_error_not_a_panic() {
    assert!(ci_rows("nope", AT, PST).is_err());
}

fn conf(name: &str, schedule: &str, enabled: bool) -> Conf {
    Conf {
        runner: name.into(),
        schedule: schedule.into(),
        description: crate::display::Shown::note("Consolidates memory"),
        enabled,
        ..Default::default()
    }
}

fn done(name: &str, ok: bool, at: i64) -> Job {
    let mut j = Job::new(jobs::Source::Agentctl, name, State::Done);
    j.ok = Some(ok);
    j.result = if ok { "WORKED" } else { "FAILED" }.into();
    j.finished = Some(at);
    j
}

#[test]
fn a_runner_row_keeps_the_summary_and_opens_its_fleet_page() {
    let confs = vec![
        conf("dream", "*-*-* 03:00:00", true),
        conf("called", "", true),
        conf("off", "hourly", false),
        conf("kicked", "", true),
        conf("faulted", "", true),
    ];
    let runs = [
        done("dream", true, 10),
        done("dream", true, 20),
        done("x", false, 30),
        done("kicked", true, 25),
    ];
    let timers = [Timer {
        activates: "agentctl@dream.service".into(),
        next: Some(99),
        ..Default::default()
    }];
    let live = HashMap::from([("faulted".to_string(), "FAILED".to_string())]);
    let mut rows = agentctl_rows(confs, &runs, &timers, &live);
    for r in &mut rows {
        r.judge(30);
    }
    let names: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(
        names,
        ["dream", "off", "kicked", "faulted"],
        "a called runner that never reported is not a schedule"
    );
    assert_eq!(
        (rows[2].schedule.as_str(), rows[2].state),
        (ON_DEMAND, JobState::Ok)
    );
    assert_eq!(rows[3].state, JobState::Never);
    rows[3].fault("FAILED");
    assert_eq!(
        rows[3].state,
        JobState::Failing,
        "an outcome older than the week still failed"
    );
    let off = &rows[1];
    assert_eq!(
        (off.id.as_str(), off.state, off.next),
        ("off", JobState::Off, None)
    );
    let r = &rows[0];
    assert_eq!(r.page, "dream");
    assert_eq!(r.schedule, "03:00 daily");
    assert_eq!(
        (r.last, r.result.as_str(), r.streak),
        (Some(20), "WORKED", 2)
    );
    assert_eq!(r.next, Some(99));
    assert_eq!((r.state, r.ok_at), (JobState::Ok, Some(20)));
    assert!(r.runs.is_empty(), "its history is the runner page's");
}

const SHOW_TIMERS: &str = "Id=day-log.timer\nDescription=Day log\n\
TimersCalendar={ OnCalendar=*-*-* 23:00:00 ; next_elapse=x }\n\n\
Id=pulse.timer\nDescription=pulse.timer\n\
TimersMonotonic={ OnBootUSec=1min ; next_elapse=x }\n\
TimersMonotonic={ OnUnitActiveUSec=5min ; next_elapse=x }\n\n\
Id=bare.timer\nDescription=bare.timer\nTimersCalendar={ OnCalendar=weekly ; next_elapse=x }\n";
const SHOW_UNITS: &str = "Id=day-log.service\nDescription=day-log.service\nResult=success\n\
ExecStart={ path=/h/bin/day-log ; argv[]=/h/bin/day-log --write ; ignore_errors=no ; }\n\n\
Id=pulse.service\nDescription=Fleet pulse\nResult=success\nExecStart=\n\n\
Id=bare.service\nDescription=bare.service\nResult=exit-code\nExecStart=\n";

fn listed(name: &str, last: Option<i64>) -> Timer {
    Timer {
        unit: format!("{name}.timer"),
        activates: format!("{name}.service"),
        next: None,
        last,
    }
}

#[test]
fn a_timer_row_reads_its_purpose_triggers_and_command() {
    let list = [
        listed("day-log", None),
        listed("pulse", None),
        listed("bare", Some(7)),
        Timer {
            unit: "agentctl-dream.timer".into(),
            activates: "agentctl@dream.service".into(),
            ..Default::default()
        },
    ];
    let mut j = done("day-log", false, 40);
    j.source = jobs::Source::Timer;
    let rows = timer_rows(
        &list,
        &systemd::show_by_id(SHOW_TIMERS),
        &systemd::show_by_id(SHOW_UNITS),
        &[j],
        "/h",
    );
    assert_eq!(rows.len(), 3, "agentctl's timer is its runner's row");
    let (day, pulse, bare) = (&rows[0], &rows[1], &rows[2]);
    assert_eq!(day.purpose, "Day log");
    assert_eq!(day.schedule, "23:00 daily");
    assert_eq!(day.inside, "~/bin/day-log --write");
    assert_eq!(day.before, "OnCalendar *-*-* 23:00:00");
    assert_eq!(day.next, None, "0 is no next start");
    assert_eq!((day.last, day.streak), (Some(40), -1));
    assert_eq!(pulse.purpose, "Fleet pulse", "falls back to the service's");
    assert_eq!(pulse.schedule, "every 5min");
    assert_eq!(pulse.before, "OnBootUSec 1min, OnUnitActiveUSec 5min");
    assert_eq!(bare.purpose, "", "a unit's own name is no purpose");
    assert_eq!(
        bare.last,
        Some(7),
        "outside the journal, systemd still knows"
    );
    assert_eq!((bare.result.as_str(), bare.ok), ("exit-code", Some(false)));
    assert_eq!((bare.streak, bare.red_since), (-1, Some(7)));
}

#[test]
fn a_cronjob_row_reads_its_annotation_and_a_suspended_one_has_no_next() {
    let id = [("namespace", "nas"), ("cronjob", "phones-backup")];
    let quiet = [("namespace", "nas"), ("cronjob", "quiet")];
    let info = |l: &[(&str, &str)]| {
        let mut v = l.to_vec();
        v.push(("schedule", "15 4 * * 0"));
        series(&v, 1.0)
    };
    let zoned = |job: &str, zone: &str| {
        series(
            &[
                ("namespace", "z"),
                ("cronjob", job),
                ("schedule", "0 4 * * *"),
                ("timezone", zone),
            ],
            1.0,
        )
    };
    let mut note = id.to_vec();
    note.push(("annotation_description", "Phone photos to the NAS"));
    let c = Cron {
        // A second scrape of the same CronJob is the same row.
        info: vec![
            info(&id),
            info(&id),
            info(&quiet),
            zoned("here", "America/Los_Angeles"),
            zoned("there", "Europe/Paris"),
            zoned("utc", "Etc/UTC"),
            zoned("unset", "local"),
        ],
        next: vec![series(&id, 500.0), series(&quiet, 600.0)],
        suspended: vec![series(&id, 0.0), series(&quiet, 1.0)],
        annotations: vec![series(&note, 1.0)],
        // A start older than the journal's week still counts as the last.
        last: vec![series(&quiet, 40.0)],
        passed: vec![],
    };
    let mut j = done("nas/phones-backup", true, 50);
    j.source = jobs::Source::K8s;
    j.secs = Some(12);
    let mut rows = k8s_rows(&c, &[j], AT, PST, "America/Los_Angeles");
    for r in &mut rows {
        r.judge(AT);
    }
    let zoned: Vec<(&str, &str)> = rows[2..]
        .iter()
        .map(|r| (r.schedule.as_str(), r.before.full()))
        .collect();
    assert_eq!(
        zoned,
        [
            ("04:00 daily", "cron 0 4 * * * America/Los_Angeles"),
            ("0 4 * * * Europe/Paris", "cron 0 4 * * * Europe/Paris"),
            ("20:00 daily", "cron 0 4 * * * UTC"),
            ("20:00 daily", "cron 0 4 * * * UTC"),
        ],
        "a cron in this zone is already local; another zone is named"
    );
    rows.truncate(2);
    let (a, b) = (&rows[0], &rows[1]);
    assert_eq!(a.id, "nas/phones-backup");
    assert_eq!(a.schedule, "20:15 Sat");
    assert_eq!(a.purpose, "Phone photos to the NAS");
    assert_eq!((a.next, a.streak), (Some(500), 1));
    assert_eq!((a.took, a.ok_at, a.fail_at), (Some(12), Some(50), None));
    assert_eq!(a.every, Some(7 * 86400), "a weekly cron starts every week");
    assert_eq!(
        a.state,
        JobState::Stale,
        "its last run is far older than two weeks"
    );
    assert_eq!(b.schedule, "20:15 Sat, suspended");
    assert_eq!(b.next, None);
    assert_eq!(
        (b.last, b.state),
        (Some(40), JobState::Off),
        "suspended is off"
    );
    assert_eq!(b.purpose, "", "no annotation is a gap, drawn amber");
}

#[test]
fn a_cronjob_start_alone_is_never_a_pass() {
    let judged = |last, passed, running| {
        let mut r = Schedule {
            every: Some(86400),
            ..Default::default()
        };
        verdict_of_start(&mut r, last, passed, running);
        r.judge(AT);
        (r.state, r.ok_at, r.fail_at)
    };
    let l = AT - 3600;
    assert_eq!(
        judged(Some(l), Some(l + 60), false),
        (JobState::Ok, Some(l + 60), None)
    );
    assert_eq!(
        judged(Some(l), Some(l - 86400), false),
        (JobState::Failing, Some(l - 86400), Some(l)),
        "no success since its last start"
    );
    assert_eq!(
        judged(Some(l), None, true).0,
        JobState::Ok,
        "still running has no verdict yet"
    );
    assert_eq!(judged(None, None, false).0, JobState::Never);
}

#[test]
fn a_word_is_mentioned_only_on_its_own() {
    assert!(mentions(
        "GitHub Actions, Org/unity-core, test.yml",
        "unity-core"
    ));
    assert!(mentions("uses test.yml.", "test.yml"));
    assert!(!mentions("Org/unity-core-playground", "unity-core"));
    assert!(!mentions("nightly_test.yml", "test.yml"));
}

#[test]
fn a_watch_is_about_the_rows_its_where_names_and_nothing_else_in_its_file() {
    let yaml = "name: n\nwhere: >-\n  GitHub, Org/app, test.yml\n  and multi.yml\nprobe: dream\n";
    let mut w = watch("nightly", "OK");
    w.place = crate::display::Shown::sub(&runner::field(yaml, "where"));
    assert_eq!(w.place, "GitHub, Org/app, test.yml and multi.yml");
    assert_eq!(
        runner::field("where: one line\nprobe: x", "where"),
        "one line"
    );
    assert_eq!(runner::field("name: none", "where"), "");

    let row = |name: &str, words: &[&str]| Schedule {
        id: name.into(),
        words: words.iter().map(|w| w.to_string()).collect(),
        ..Default::default()
    };
    assert!(about(&row("app / Multi", &["app", "multi.yml"]), &w));
    assert!(
        !about(&row("app / Perf", &["app", "perf.yml"]), &w),
        "another file"
    );
    assert!(
        !about(&row("x / Tests", &["x", "test.yml"]), &w),
        "another repo"
    );
    assert!(!about(&row("dream", &["dream"]), &w), "probe is not where");
    assert!(
        about(&row("nightly", &["nightly"]), &w),
        "the watch's own name"
    );
}

fn watch(name: &str, state: &str) -> Watch {
    Watch {
        watch: name.into(),
        state: state.into(),
        severity: "urgent".into(),
        ..Default::default()
    }
}

fn red(slug: &str, what: &str, outcome: &str) -> Red {
    Red {
        slug: slug.into(),
        red_key: what.into(),
        result: outcome.into(),
        ..Default::default()
    }
}

#[test]
fn an_open_red_names_the_triage_and_the_route_fills_after() {
    let w = watch("nightly", "TRIP");
    let routes = reds::parse_routes(
        "watch nightly\tagent\tnightly-fix\t#size/m nightly:app\nother\t-\t-\t\n",
    );
    assert_eq!(routes.len(), 1, "a dash is no route");
    let held = Held {
        queued: HashMap::from([("app".to_string(), 2)]),
        ..Default::default()
    };
    let reds = [
        red("ar-1", "watch nightly", "no fix"),
        red("ar-2", "watch elsewhere", "still red"),
    ];
    let mut row = Schedule {
        kind: CI.into(),
        ..Default::default()
    };
    join(&mut row, &[&w], &routes, &reds, &held, "2026-11-25");
    assert_eq!(row.triage, "no fix ar-1");
    assert_eq!(row.open, ["ar-1 (no fix)"]);
    assert_eq!(
        row.after,
        [
            "Sentinel nightly (pages urgent, tripped)",
            "triage agent nightly-fix",
            "nightly:app releases 2 held items",
        ]
    );
    join(&mut row, &[&w], &routes, &[], &held, "2026-11-25");
    assert_eq!(
        row.triage, "agent nightly-fix",
        "no item: the route it would take"
    );
}

#[test]
fn a_nightly_hold_counts_its_queued_items_and_the_board_rows_due_that_night() {
    let row = |state: &str, tags: &[&str]| {
        tasks::Row::from(board_feed::Row {
            state: state.into(),
            tags: tags.iter().map(|t| t.to_string()).collect(),
            ..Default::default()
        })
    };
    let f = tasks::Feed {
        rows: vec![
            row("open", &["nightly/app", "of/ar-1"]),
            row("doing", &["nightly/app"]),
            row("open", &["nightly/app/2026-11-24"]),
            row("open", &["nightly/app/2026-11-25"]),
            row("open", &["nightly/app/2026-11-26"]),
            row("open", &["nightly/web"]),
            row("open", &["size/m"]),
        ],
        ..Default::default()
    };
    let item = |tags: &str| queue::Item {
        tags: tags.into(),
        ..Default::default()
    };
    let held = Held::read(&[item("nightly:App size/s"), item("after:x")], Some(&f));
    assert_eq!(
        held.count("app", "2026-11-25"),
        3,
        "the queued item, the undated row and tonight's row; not a started row, \
             a row whose night has passed or one for a later night"
    );
    assert_eq!(held.count("App", "2026-11-26"), 3, "tomorrow's row instead");
    assert_eq!(held.count("web", "2026-11-25"), 1);
    assert_eq!(
        Held::read(&[], None).count("app", "2026-11-25"),
        0,
        "an unread board holds nothing"
    );
}

#[test]
fn a_runner_and_a_unit_match_their_own_reds_and_routes() {
    let routes = reds::parse_routes("runner dream\talert\t-\t\n");
    let mut row = Schedule {
        kind: AGENTCTL.into(),
        id: "dream".into(),
        unit: "agentctl@dream.service".into(),
        ..Default::default()
    };
    join(&mut row, &[], &routes, &[], &Held::default(), "");
    assert_eq!(row.triage, "alert");
    let reds = [red("ar-3", "unit agentctl@dream.service", "fixing")];
    join(&mut row, &[], &routes, &reds, &Held::default(), "");
    assert_eq!(row.triage, "fixing ar-3");
    let mut none = Schedule {
        kind: K8S.into(),
        ..Default::default()
    };
    join(&mut none, &[], &routes, &[], &Held::default(), "");
    assert_eq!(none.triage, "-", "no watch and no route says so");
}

/// A row whose newest run, a minute before AT, set `streak`; 0 has never run.
fn row(kind: &str, name: &str, streak: i32, purpose: &str) -> Schedule {
    let mut r = Schedule {
        kind: kind.into(),
        id: name.into(),
        streak,
        last: (streak != 0).then_some(AT - 60),
        purpose: Shown::note(purpose),
        triage: Shown::note_kept("-"),
        ..Default::default()
    };
    r.judge(AT);
    r
}

fn said(s: &Schedules) -> (String, String, crate::view::Tone) {
    let (rows, t) = crate::table::View::default().summary(&s.rows);
    let p = super::page::page(s, &rows, t, "");
    let crate::view::Part::Tiles { tiles } = &p[0].parts[0] else {
        panic!("no tiles")
    };
    let t: Vec<String> = tiles
        .iter()
        .map(|t| format!("{} {}", t.label.full(), t.value.full()))
        .collect();
    let crate::view::Part::Tiles { tiles: read } = &p[0].parts[1] else {
        panic!("no CI read tile")
    };
    assert_eq!(read[0].label.full(), "CI read");
    assert_eq!(
        read[0].tone,
        crate::view::Tone::warn_if(s.ci_at.is_none(), crate::view::Tone::Plain)
    );
    (
        t.join(", "),
        read[0].value.full().to_string(),
        tiles[1].tone,
    )
}

#[test]
fn exceptions_lead_and_the_page_tiles_count_them() {
    let mut quiet = row(TIMER, "quiet", 4, "why");
    quiet.every = Some(10);
    quiet.judge(AT);
    let mut off = row(TIMER, "off", 4, "");
    off.off = true;
    off.judge(AT);
    let mut rows = vec![
        off,
        row(TIMER, "b", 3, "why"),
        row(K8S, "gap", 1, ""),
        row(CI, "a", 2, "why"),
        row(CI, "new", 0, "why"),
        quiet,
        row(TIMER, "red", -6, "why"),
    ];
    rank(&mut rows);
    let names: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(names, ["red", "quiet", "new", "gap", "a", "b", "off"]);
    let mut s = Schedules {
        at: AT,
        ci_at: Some(AT - 600),
        rows,
        ..Schedules::default()
    };
    assert_eq!(
        said(&s),
        (
            "scheduled 7, failing 1, stale 1, never ran 1, off 1, no purpose 2".into(),
            "CI read 10m ago".into(),
            crate::view::Tone::Bad
        )
    );
    assert_eq!(
        s.says(),
        "7 scheduled: 1 failing, 1 stale, 1 never ran, 1 off, 2 no purpose, CI read 10m ago"
    );
    s.ci_at = None;
    assert_eq!(said(&s).1, "CI not read");
    assert!(s.says().ends_with("CI not read"));
}

#[test]
fn within_a_class_the_soonest_start_leads_and_no_next_start_is_last() {
    let at = |name: &str, next: Option<i64>| {
        let mut r = row(TIMER, name, 3, "why");
        r.next = next;
        r
    };
    let mut rows = vec![
        at("none", None),
        at("late", Some(AT + 7200)),
        at("soon", Some(AT + 60)),
    ];
    let mut red = row(TIMER, "red", -2, "why");
    red.next = Some(AT + 99999);
    rows.push(red);
    rank(&mut rows);
    let names: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(names, ["red", "soon", "late", "none"]);
    assert_eq!(
        Schedule::COLUMNS[4],
        "next",
        "next is drawn, after schedule"
    );
}

#[test]
fn the_table_filters_by_kind_repo_and_state_and_sorts_the_longest_red_first() {
    let mut ci = row(CI, "app / Tests", -6, "why");
    ci.repo = "app".into();
    let rows = vec![
        ci,
        row(TIMER, "pulse", 3, ""),
        row(TIMER, "log", -1, "the words"),
    ];
    let names = |v: View| -> Vec<String> { v.apply(&rows).iter().map(|r| r.id.clone()).collect() };
    let view = |q: &str, s: &str| View::new::<Schedule>(q, s, "", "");
    assert_eq!(names(view("kind:timer", "")), ["pulse", "log"]);
    assert_eq!(names(view("repo:app", "")), ["app / Tests"]);
    assert_eq!(names(view("", "failing")), ["app / Tests", "log"]);
    assert_eq!(names(view("state:ok", "")), ["pulse"]);
    assert_eq!(names(view("", "no-purpose")), ["pulse"]);
    assert_eq!(
        names(view("words", "")),
        ["log"],
        "a word searches the purpose"
    );
    let by_streak = View::new::<Schedule>("", "", "streak", "desc");
    assert_eq!(names(by_streak), ["app / Tests", "log", "pulse"]);
}

#[test]
fn status_says_how_it_stands_what_is_on_it_and_when_next() {
    let mut r = row(CI, "x", -6, "why");
    r.red_since = Some(AT - 5 * 86400);
    r.triage = Shown::note_kept("no fix ar-1");
    r.next = Some(AT + 12 * 3600);
    assert_eq!(
        status(&r, AT, PST),
        "failing since 11-01, triage no fix ar-1, next 02:00"
    );
    let mut r = row(TIMER, "x", 2, "why");
    r.next = Some(AT + 3 * 86400);
    assert_eq!(status(&r, AT, PST), "ok, next 11-09 14:00");
    assert_eq!(status(&row(K8S, "x", 0, ""), AT, PST), "never ran");
    let mut r = row(TIMER, "x", 2, "why");
    r.every = Some(300);
    r.last = Some(AT - 3600);
    r.judge(AT);
    assert_eq!(
        status(&r, AT, PST),
        "stale, no run in 1h, and it starts every 5m"
    );
}

/// `agentctl liveness --peek` ending at this exit code with this stdout.
struct Liveness(i32, &'static str);

impl Runner for Liveness {
    fn run(&self, argv: &[String]) -> Result<String, String> {
        Err(format!("its exit code is dropped: {argv:?}"))
    }
    fn output(&self, argv: &[String]) -> Result<(i32, String), String> {
        assert_eq!(argv, ["agentctl", "liveness", "--peek"]);
        Ok((self.0, self.1.into()))
    }
}

#[test]
fn a_liveness_run_that_failed_is_an_error_on_the_page_not_no_faults() {
    let dir = std::env::temp_dir().join(format!("hub-core-liveness-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut paths = fleet::Paths::from_env();
    paths.agents = dir.clone();
    paths.jobs.agentctl = dir.clone();
    let read = |code, out| {
        let (mut rows, mut errors) = (vec![], vec![]);
        let live = read_liveness(&Liveness(code, out));
        let live = read_agentctl(&paths, AT, &[], live, &mut rows, &mut errors);
        errors.retain(|e| e.starts_with("liveness: "));
        (live.len(), errors)
    };
    let failed = |why: &str| {
        let e = format!("liveness: agentctl liveness --peek exited {why}");
        (0, vec![e])
    };
    assert_eq!(read(0, ""), (0, vec![]), "no faults");
    assert_eq!(read(1, "dream: FAILED\n"), (1, vec![]), "a fault");
    assert_eq!(
        read(1, "fleet: no runner has reported an outcome\n"),
        (0, vec![]),
        "the fleet-wide fault is the watch's, and still an answer"
    );
    assert_eq!(read(2, ""), failed("2"));
    assert_eq!(read(2, "bad: conf\nmore\n"), failed("2: bad: conf"));
    assert_eq!(read(1, ""), failed("1"), "a refusal: no fault line");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_liveness_fault_folds_into_the_state_and_says_why() {
    let live = parse_liveness(
        "inbox-plan: FAILED\nfleet: no runner has reported an outcome\n\
             dream: timer fired Thu 03:00 but no run since (last run 2d ago, result=success)\n\
             fresh: never reported an outcome\n",
    );
    assert_eq!(
        live.len(),
        3,
        "the fleet-wide line is the watch's: {live:?}"
    );
    let mut plan = row(AGENTCTL, "inbox-plan", 4, "why");
    plan.fault(&live["inbox-plan"]);
    assert_eq!(
        (plan.state, plan.state_why.full()),
        (JobState::Failing, "liveness: FAILED")
    );
    let mut dream = row(AGENTCTL, "dream", 4, "why");
    dream.fault(&live["dream"]);
    assert_eq!(dream.state, JobState::Stale);
    assert!(status(&dream, AT, PST).starts_with("stale, liveness: timer fired Thu 03:00"));
    let mut unarmed = row(AGENTCTL, "unarmed", 4, "why");
    unarmed.fault("timer not armed, it never fires (agentctl reload)");
    assert_eq!(unarmed.state, JobState::Failing);
    let mut fresh = row(AGENTCTL, "fresh", 0, "why");
    fresh.fault(&live["fresh"]);
    assert_eq!(
        fresh.state,
        JobState::Never,
        "a runner that never ran stays never"
    );
}

#[test]
fn a_timer_that_never_fired_reads_never_and_its_interval_comes_from_systemd() {
    let mut t = listed("fresh", None);
    t.next = Some(AT + 3600);
    let rows = timer_rows(&[t], &HashMap::new(), &HashMap::new(), &[], "/h");
    let mut r = rows[0].clone();
    r.triage = Shown::note_kept("-");
    r.judge(AT);
    assert_eq!((r.state, r.state.level()), (JobState::Never, Level::Warn));
    assert_eq!(status(&r, AT, PST), "never ran, next 15:00");
    let t = Timer {
        next: Some(700),
        last: Some(400),
        ..Default::default()
    };
    assert_eq!(timer_every(&t), Some(300));
}

#[test]
fn the_streak_reads_as_its_colour_and_count() {
    assert_eq!(row(CI, "x", -6, "").streak_text(), "red 6");
    assert_eq!(row(CI, "x", 9, "").streak_text(), "green 9");
    assert_eq!(row(CI, "x", 0, "").streak_text(), "");
}

#[test]
fn the_tab_reads_back_the_same_so_a_restart_can_load_it() {
    let list = [listed("day-log", None), listed("bare", Some(7))];
    let mut rows = timer_rows(
        &list,
        &systemd::show_by_id(SHOW_TIMERS),
        &systemd::show_by_id(SHOW_UNITS),
        &[done("day-log", false, 40)],
        "/h",
    );
    let mut off = row(TIMER, "off", 4, "");
    (off.off, off.grace, off.words) = (true, 600, vec!["off".into()]);
    rows.push(off);
    assert!(rows.iter().any(|r| !r.unit.is_empty()));
    let s = Schedules {
        at: AT,
        ci_at: Some(AT - 600),
        rows,
        errors: vec![crate::display::Shown::note("k8s: kubectl not found")],
    };
    crate::assert_reads_back(&s);
}

mod the_page {
    use super::super::page::{self, cols, key};
    use super::*;
    use crate::view::{How, Kind, Part, Tone};

    fn sample() -> Schedules {
        let row = |kind: &str, name: &str, page: &str| Schedule {
            kind: kind.into(),
            id: name.into(),
            page: page.into(),
            ..Schedule::default()
        };
        Schedules {
            at: 1_794_002_400,
            ci_at: None,
            rows: vec![
                row("ci", "app / Tests", ""),
                row("agentctl", "dream", "dream"),
                row("timer", "journal", ""),
            ],
            errors: vec![Shown::note("k8s: prometheus down")],
        }
    }

    fn build(s: &Schedules, open: &str) -> Vec<crate::view::Section> {
        let (rows, t) = View::default().summary(&s.rows);
        page::page(s, &rows, t, open)
    }

    fn table(p: &[crate::view::Section]) -> &crate::view::Table {
        p[0].parts
            .iter()
            .find_map(|x| match x {
                Part::Table(t) => Some(&**t),
                _ => None,
            })
            .expect("a table")
    }

    #[test]
    fn the_columns_are_the_rows_columns_less_result_and_repo() {
        let keys: Vec<&str> = cols().iter().map(|c| c.key).collect();
        let all = Schedule::COLUMNS;
        assert_eq!(keys, all[..all.len() - 2]);
        assert_eq!(all[all.len() - 2..], ["result", "repo"]);
    }

    #[test]
    fn a_row_opens_its_detail_and_an_agentctl_row_its_runner() {
        let s = sample();
        let shut = build(&s, "");
        assert_eq!(shut.len(), 1, "no row open, no detail");
        let rows = &table(&shut).rows;
        let go = |i: usize| rows[i].go.as_ref().unwrap();
        assert_eq!(
            (go(0).key, go(0).pick.as_str(), go(0).how),
            (page::OPEN, "ci|app / Tests", How::Flip)
        );
        assert_eq!((go(1).key, go(1).pick.as_str()), (page::GO_RUNNER, "dream"));

        let open = build(&s, &key(&s.rows[2]));
        assert_eq!(table(&open).rows[2].kind, Kind::Sel);
        assert_eq!(open[1].id, "detail");
        assert_eq!(open[1].head.as_ref().unwrap().name.full(), "journal");
    }

    #[test]
    fn the_detail_says_a_purpose_is_missing_and_folds_older_runs() {
        let mut s = sample();
        s.rows[0].runs = (0..5).map(|i| run(Some(i % 2 == 0), 100 - i)).collect();
        let p = build(&s, &key(&s.rows[0]));
        let parts = &p[1].parts;
        assert!(
            matches!(&parts[0], Part::Tiles { tiles } if tiles[0].label.full() == "Purpose" && tiles[0].value.full() == "Missing" && tiles[0].tone == Tone::Warn && tiles[0].sub[0].text.full().starts_with("no purpose written"))
        );
        let runs = parts
            .iter()
            .filter(|x| matches!(x, Part::Field { label: "Run", .. }))
            .count();
        assert_eq!(runs, 2, "two runs open");
        assert!(
            matches!(parts.last(), Some(Part::Fold { name, parts, .. }) if name.full() == "+3 older" && parts.len() == 3)
        );
    }

    #[test]
    fn the_table_says_why_it_is_empty_and_the_section_what_was_not_read() {
        let s = sample();
        let p = build(&s, "");
        assert!(
            matches!(&p[0].parts[2], Part::Tiles { tiles } if tiles[0].label.full() == "Schedule sources" && tiles[0].tone == Tone::Warn && tiles[0].sub[0].text.full() == "unread: k8s: prometheus down")
        );
        let (rows, t) = View::new::<Schedule>("nothing-matches", "", "", "").summary(&s.rows);
        let none = page::page(&s, &rows, t, "");
        assert_eq!(
            table(&none).empty.as_ref().unwrap().full(),
            "No schedule matches."
        );
        let blank = Schedules {
            rows: vec![],
            ..sample()
        };
        assert_eq!(
            table(&build(&blank, "")).empty.as_ref().unwrap().full(),
            "Nothing is scheduled."
        );
    }
}
