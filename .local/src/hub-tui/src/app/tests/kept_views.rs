//! Views the human asked to keep as they are: Log Day's numbers per project per hour, and its
//! list of days (`h`). #7610 replaced both with bar charts on an assumption (2026-12-30).

use super::*;
use chrono::TimeZone;

/// A PR of `project` merged at `hour` local time.
fn pr(project: &str, hour: u32) -> serde_json::Value {
    let at = chrono::Local
        .with_ymd_and_hms(2026, 11, 3, hour, 7, 0)
        .unwrap();
    serde_json::json!({"repo": project, "project": project, "area": project, "merged_at": at.to_rfc3339()})
}

fn day_app(merged: Vec<serde_json::Value>) -> App {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut a = log_app(tx);
    a.log_inner = "day";
    let rec = serde_json::json!({
        "date": "2026-11-03", "live": true, "gathered_at": "2026-11-03T12:26:03-08:00",
        "merged": merged, "usage": [{"project": "TOTAL", "sessions": 65}],
        "timeline": ["2026-11-03 11:50  dotfiles:1  new: NEEDS"]
    });
    let old = serde_json::json!({
        "date": "2026-11-02", "merged": [pr("dotfiles", 9)],
        "ci": {"repos": {"a": {"cost": {"runs": 204, "hours": {"pool": 186.6, "gate": 161.0}}}}}
    });
    let b = a.boards.as_mut().unwrap();
    b.hist = vec![
        boards::day_row("2026-11-02", &old),
        boards::day_row("2026-11-03", &rec),
    ];
    b.rec = Some(rec);
    a
}

fn rows(a: &mut App, w: u16) -> Vec<String> {
    screen(a, w, 60)
        .lines()
        .map(|l| l.trim_end().to_string())
        .collect()
}

#[test]
fn log_day_prints_a_number_per_project_per_hour_and_no_bars() {
    let long = "a-very-long-project-name-indeed";
    let mut a = day_app(vec![pr("dotfiles", 8), pr("dotfiles", 10), pr(long, 10)]);
    let t = rows(&mut a, 160);
    let at = t
        .iter()
        .position(|l| l.trim() == "Merged by hour")
        .unwrap_or_else(|| panic!("no grid in\n{}", t.join("\n")));
    let grid: Vec<&str> = t[at + 1..at + 5].iter().map(|l| l.trim_start()).collect();
    assert_eq!(
        grid,
        [
            "hour                     08 09 10  all",
            "dotfiles                  1  .  1    2",
            "a-very-long-project-name  .  .  1    1",
            "merged                    1  .  2    3",
        ]
    );
    let all = t.join("\n");
    assert!(all.contains("HISTORY (2)  h lists the days"), "{all}");
    assert!(
        !all.contains(|c| ('\u{2581}'..='\u{2588}').contains(&c)),
        "a bar is drawn: {all}"
    );
}

#[test]
fn every_hour_of_a_whole_day_shows_at_80_columns() {
    let mut a = day_app((0..24).map(|h| pr("unity-core-playground", h)).collect());
    let t = rows(&mut a, 80);
    let head = t
        .iter()
        .find(|l| l.trim_start().starts_with("hour "))
        .unwrap();
    // The total gives way before an hour does.
    assert!(
        head.contains(" 00 01 ") && head.ends_with(" 22 23"),
        "{head}"
    );
}

#[test]
fn h_lists_the_days_in_numbers_and_enter_opens_one() {
    let mut a = day_app(vec![pr("dotfiles", 8), pr("trader", 10)]);
    a.handle(key('h'));
    let t = rows(&mut a, 120).join("\n");
    let words = |l: &str| l.split_whitespace().collect::<Vec<_>>().join(" ");
    let lines: Vec<String> = t.lines().map(words).collect();
    let at = lines
        .iter()
        .position(|l| l == "DAY MERGED REPOS SESSIONS CI H AREAS")
        .unwrap_or_else(|| panic!("no day list in\n{t}"));
    assert_eq!(
        lines[at + 1],
        "Tue 11-03 live 2 2 65 - dotfiles 1, trader 1"
    );
    assert_eq!(lines[at + 2], "Mon 11-02 1 1 - 186.6 dotfiles 1");
    // Esc closes it on the same day; j, k and Enter open the one picked.
    a.handle(arrow(KeyCode::Esc));
    assert!(!a.log.days && a.day.is_none());
    for k in [
        key('h'),
        key('j'),
        key('k'),
        key('j'),
        arrow(KeyCode::Enter),
    ] {
        a.handle(k);
    }
    assert!(!a.log.days);
    assert_eq!(a.day.as_deref(), Some("2026-11-02"));
}
