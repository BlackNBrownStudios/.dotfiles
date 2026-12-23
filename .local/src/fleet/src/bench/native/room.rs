//! `fleet-bench room` and the board's two numbers behind it: how many agent rows the active profile's
//! boards hold and the days the fleet takes to clear them at its current rate.

use super::conf;
use super::io::{self, Cache};
use crate::bench::board;
use crate::bench::vals::round1;
use fleet_base::json::{self, Value};
use std::path::Path;

/// The active profile's agent boards: `open` counts the open and started agent rows, `days` is their
/// weight over the weight the agent rows closed with a PR shipped a day across the feed's done window
/// (BOARD_SHIP_DAYS), one decimal. The rate is floored at one weight a day, so a board that shipped
/// nothing reads its whole weight in days and trips.
pub(super) struct Reading {
    pub open: String,
    pub days: String,
}

impl Reading {
    fn unread() -> Reading {
        Reading {
            open: "?".into(),
            days: "?".into(),
        }
    }
}

/// `?` for both when the feed or the profile cannot be read. One profile is the unit dispatch pulls
/// from, and a project with automation off is left out.
pub(super) fn reading(cache: &Cache) -> Reading {
    let profile = super::chain_run::profile();
    if profile.is_empty() {
        return Reading::unread();
    }
    let (rc, feed) = cache.read(&io::words(&conf::get("BENCH_BOARD_CMD")));
    let window: f64 = conf::BOARD_SHIP_DAYS.parse().unwrap_or(7.0);
    (rc == 0)
        .then(|| json::parse(&feed))
        .flatten()
        .and_then(|f| numbers(&f, &profile, window))
        .unwrap_or_else(Reading::unread)
}

fn numbers(feed: &Value, profile: &str, window: f64) -> Option<Reading> {
    let Value::Arr(rows) = feed.at("rows") else {
        return None;
    };
    let ours = |r: &&Value| r.str_at("profile") == profile && board::agent_row(r);
    let weight = |r: &Value| r.at("weight").as_f64().unwrap_or(0.0);
    let on: Vec<&Value> = rows
        .iter()
        .filter(ours)
        .filter(|r| matches!(r.str_at("state"), "open" | "doing"))
        .collect();
    let shipped: f64 = feed
        .at("done")
        .items()
        .iter()
        .filter(ours)
        .filter(|r| !r.at("prs").items().is_empty())
        .map(weight)
        .sum();
    let held: f64 = on.iter().map(|r| weight(r)).sum();
    Some(Reading {
        open: on.len().to_string(),
        days: json::num(round1(held / (shipped / window).max(1.0))),
    })
}

/// The room line for `r` against `max` (board_days_max), and 1 when the board is past it. Information
/// only: nothing holds a filer on it, and no threshold is no limit.
fn line(r: &Reading, max: Option<&str>) -> (String, i32) {
    let Reading { open, days } = r;
    if open == "?" {
        return ("room: board_days ?, the board feed is unreadable".into(), 0);
    }
    let Some(max) = max.filter(|m| !m.is_empty()) else {
        return (
            format!("room: board_days {days}, board_open {open}, no board_days_max"),
            0,
        );
    };
    let n = |s: &str| s.parse::<f64>().unwrap_or(0.0);
    if n(days) > n(max) {
        return (
            format!("full: board_days {days} past board_days_max {max}, board_open {open}"),
            1,
        );
    }
    (
        format!("room: board_days {days} of board_days_max {max}, board_open {open}"),
        0,
    )
}

/// The room line for `r` against the threshold in force, and its exit code.
fn room(r: &Reading) -> (String, i32) {
    let bars = conf::get("KPI_THRESHOLDS");
    let lines = fleet_base::checkout::settings()
        .and_then(|s| s.kpi_lines(Path::new(&bars)))
        .unwrap_or_default();
    line(r, crate::bench::vals::kv_last(&lines, "board_days_max"))
}

/// `store room-read`: `<open> <days>`, then the room line.
pub(super) fn lines(cache: &Cache) -> String {
    let r = reading(cache);
    format!("{} {}\n{}\n", r.open, r.days, room(&r).0)
}

pub(super) fn verb(_args: &[String]) -> i32 {
    match Cache::open() {
        Ok(cache) => {
            let (text, rc) = room(&reading(&cache));
            io::out(&(text + "\n"));
            rc
        }
        Err(e) => {
            io::say(&e);
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_board_counts_one_profiles_agent_rows_and_floors_the_rate() {
        let row = |x: &str| format!(r#"{{"profile":"p","owner":"agent","weight":3,{x}}}"#);
        let feed = |done: &str| {
            let rows = [
                row(r#""state":"open""#),
                row(r#""state":"doing""#),
                row(r#""state":"done""#),
                row(r#""state":"open","automation":false"#),
                row(r#""state":"open","owner":"human""#).replacen(r#""owner":"agent","#, "", 1),
                row(r#""state":"open""#).replace(r#""p""#, r#""q""#),
            ]
            .join(",");
            json::parse(&format!(r#"{{"rows":[{rows}],"done":[{done}]}}"#)).expect("feed")
        };
        let r = numbers(&feed(""), "p", 7.0).expect("rows");
        assert_eq!((r.open.as_str(), r.days.as_str()), ("2", "6"));
        let shipped = [row(r#""prs":["a"]"#).replace("3", "28"), row(r#""prs":[]"#)].join(",");
        let r = numbers(&feed(&shipped), "p", 7.0).expect("rows");
        assert_eq!(r.days, "1.5");
        assert!(numbers(&json::parse("{}").expect("json"), "p", 7.0).is_none());
    }

    #[test]
    fn the_line_says_full_only_past_the_bar() {
        let r = Reading {
            open: "9".into(),
            days: "4.5".into(),
        };
        assert_eq!(line(&r, Some("4")).1, 1);
        assert_eq!(
            line(&r, Some("4.5")).0,
            "room: board_days 4.5 of board_days_max 4.5, board_open 9"
        );
        assert_eq!(
            line(&r, None).0,
            "room: board_days 4.5, board_open 9, no board_days_max"
        );
        assert_eq!(line(&Reading::unread(), Some("1")).1, 0);
    }
}
