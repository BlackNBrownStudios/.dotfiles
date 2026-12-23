//! kpi.sh's trainee_days over the dispatch logs (bash-callgraph band 1, plan P145): the week of
//! trainee landings with the floor's causes.

use crate::clock;
use crate::json::{self, Value};
use std::collections::HashSet;

/// The JSON objects among a log's lines, a line that is not one skipped (`fromjson? | objects`).
fn objects(text: &str) -> impl Iterator<Item = Value> + '_ {
    text.lines()
        .filter_map(json::parse)
        .filter(|v| matches!(v, Value::Obj(_)))
}

/// trainee_days' lines for the 7 UTC days up to `now`, newest first: the items a free agent landed
/// that day (a done item landed whose lane_run the lane log calls a trainee run, its agent not
/// claude), and on a day with none the floor's causes, the last three and a count before. The
/// item's `trainee` field is no landing: a row Claude redid, or landed for a trainee, keeps it.
pub fn trainee_days(now: i64, items: &str, lanes: &str, floor: &str) -> String {
    let runs: HashSet<String> = objects(lanes)
        .filter(|l| l.at("lane").as_str() == Some("trainee"))
        .filter_map(|l| l.at("id").as_str().map(String::from))
        .collect();
    let landed: Vec<String> = objects(items)
        .filter(|i| i.at("outcome").as_str() == Some("landed"))
        .filter(|i| {
            i.at("agent").as_str() != Some("claude")
                && i.at("lane_run").as_str().is_some_and(|r| runs.contains(r))
        })
        .map(|i| json::head(i.at("finished").as_str().unwrap_or(""), 10).to_string())
        .collect();
    let causes: Vec<Value> = objects(floor).collect();
    let mut out = String::from(
        "- Last 7 days (UTC), items a free agent landed, else why the floor started no trainee run that day:\n",
    );
    for i in 0..7 {
        let day = clock::utc_z(now - i * 86400);
        let d = &day[..10];
        let n = landed.iter().filter(|l| *l == d).count();
        if n > 0 {
            out += &format!("  - {d}: {n} landed\n");
            continue;
        }
        let mut why: Vec<String> = Vec::new();
        for c in causes
            .iter()
            .filter(|c| json::head(c.at("ts").as_str().unwrap_or(""), 10) == d)
        {
            let w = format!("{} ({})", c.at("why").text(), c.at("host").text());
            if !why.contains(&w) {
                why.push(w);
            }
        }
        let said = match why.len() {
            0 => "no floor cause recorded".to_string(),
            k if k > 3 => format!("{}; and {} earlier", why[k - 3..].join("; "), k - 3),
            _ => why.join("; "),
        };
        out += &format!("  - {d}: 0 landed; {said}\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> i64 {
        clock::epoch(s).unwrap()
    }

    #[test]
    fn trainee_days_names_the_floor_causes_on_a_day_with_no_landing() {
        let now = at("2026-12-19T12:00:00");
        let items = "{\"outcome\":\"landed\",\"agent\":\"nim\",\"trainee\":\"nim:x\",\"lane_run\":\"r1\",\"finished\":\"2026-12-19T01:00:00Z\"}\n\
                     {\"outcome\":\"landed\",\"lane_run\":\"r1\",\"finished\":\"2026-12-19T02:00:00Z\"}\n\
                     {\"outcome\":\"landed\",\"lane_run\":\"r2\",\"finished\":\"2026-12-18T02:00:00Z\"}\n\
                     not json\n";
        let lanes = "{\"lane\":\"trainee\",\"id\":\"r1\"}\n{\"lane\":\"main\",\"id\":\"r2\"}\n";
        let floor = (1..=5)
            .map(|k| {
                format!("{{\"ts\":\"2026-12-18T0{k}:00:00Z\",\"why\":\"w{k}\",\"host\":\"h\"}}\n")
            })
            .chain([
                "{\"ts\":\"2026-12-17T01:00:00Z\",\"why\":\"pool empty\",\"host\":\"h\"}\n".into(),
            ])
            .chain([
                "{\"ts\":\"2026-12-17T02:00:00Z\",\"why\":\"pool empty\",\"host\":\"h\"}\n".into(),
            ])
            .collect::<String>();
        let got = trainee_days(now, items, lanes, &floor);
        let lines: Vec<&str> = got.lines().collect();
        assert_eq!(lines.len(), 8);
        assert_eq!(lines[1], "  - 2026-12-19: 2 landed");
        assert_eq!(
            lines[2],
            "  - 2026-12-18: 0 landed; w3 (h); w4 (h); w5 (h); and 2 earlier"
        );
        assert_eq!(lines[3], "  - 2026-12-17: 0 landed; pool empty (h)");
        assert_eq!(
            lines[7],
            "  - 2026-12-13: 0 landed; no floor cause recorded"
        );
    }

    #[test]
    fn trainee_days_leaves_out_claudes_redo_of_a_rejected_row() {
        let now = at("2026-12-19T12:00:00");
        // Claude's redo keeps the trainee field, its lane_run its own run's or still the trainee's.
        let items = r#"{"outcome":"landed","agent":"claude","trainee":"agy:carbon","lane_run":"c1","finished":"2026-12-19T01:00:00Z"}
{"outcome":"landed","agent":"claude","trainee":"agy:carbon","lane_run":"t1","finished":"2026-12-19T02:00:00Z"}
{"outcome":"landed","agent":"claude","trainee":"agy:carbon","lane_run":"c1","finished":"2026-12-18T01:00:00Z"}
{"outcome":"landed","agent":"agy","trainee":"agy:carbon","lane_run":"t2","finished":"2026-12-18T02:00:00Z"}"#;
        let lanes = r#"{"lane":"trainee","id":"t1"}
{"lane":"trainee","id":"t2"}
{"lane":"opus","id":"c1"}"#;
        let got = trainee_days(now, items, lanes, "");
        let lines: Vec<&str> = got.lines().collect();
        assert_eq!(
            lines[1],
            "  - 2026-12-19: 0 landed; no floor cause recorded"
        );
        assert_eq!(lines[2], "  - 2026-12-18: 1 landed");
    }
}
