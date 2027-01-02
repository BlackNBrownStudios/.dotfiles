//! The fix tries a board row has left: DISPATCH_FIX_TRIES (dispatch_conf.rs) less the failures the
//! dispatch store's verdicts.jsonl holds since the row's last `cleared`, 0 once one of them holds it.
//! settle-after returns the items after a failed one only while its row has a try left
//! (settleafter.rs), and dispatch's own hold reads the same rule (dispatch/records.rs in_force).

use crate::dispatch_conf::{verdicts_file, verdicts_read, Conf};
use fleet_base::json::{self, Value};
use std::path::Path;

/// A row: its project, lane and key, and the item whose own end a try leaves out ("" for none).
struct Row<'a> {
    project: &'a str,
    owner: &'a str,
    key: &'a str,
    item: &'a str,
}

fn is(v: &Value, k: &str, want: &str) -> bool {
    v.at(k).as_str() == Some(want)
}

/// The failures among one row's verdicts, in file order, since its last `cleared`.
pub fn failed_since_clear<'a>(rows: &[&'a Value]) -> Vec<&'a Value> {
    let after = rows
        .iter()
        .rposition(|v| is(v, "verdict", "cleared"))
        .map_or(0, |c| c + 1);
    let failed = rows[after..].iter().filter(|v| is(v, "verdict", "failed"));
    failed.copied().collect()
}

/// `tries` less those `failed`, never below 0; 0 when one of them holds the row.
pub fn tries_left(failed: &[&Value], tries: i64) -> i64 {
    if failed.iter().any(|v| v.at("hold") == &Value::Bool(true)) {
        return 0;
    }
    (tries - failed.len() as i64).max(0)
}

/// The tries `row` has left in the `verdicts` file's text. A failure the item's own end wrote is not a
/// try. A line that is not a JSON object is skipped.
fn count(verdicts: &str, row: &Row, tries: i64) -> i64 {
    let all: Vec<Value> = verdicts.lines().filter_map(json::parse).collect();
    let mine: Vec<&Value> = all
        .iter()
        .filter(|v| matches!(v, Value::Obj(_)))
        .filter(|v| {
            is(v, "project", row.project) && is(v, "owner", row.owner) && is(v, "key", row.key)
        })
        .collect();
    let own_end = format!("queue item {} ended", row.item);
    let mut failed = failed_since_clear(&mine);
    failed.retain(|v| {
        row.item.is_empty() || !v.at("reason").as_str().unwrap_or("").starts_with(&own_end)
    });
    tries_left(&failed, tries)
}

/// The tries row `project`:`key` of lane `owner` has left, the failure `item`'s own end wrote left
/// out; every try with no verdicts log. Err names the conf or the log that could not be read.
pub fn left(project: &str, owner: &str, key: &str, item: &str) -> Result<i64, String> {
    let tries = Conf::load()?.whole("DISPATCH_FIX_TRIES")?;
    let row = Row {
        project,
        owner,
        key,
        item,
    };
    left_in(&verdicts_file(), &row, tries)
}

/// [`left`] by the verdicts log at `file`, of `tries`.
fn left_in(file: &Path, row: &Row, tries: i64) -> Result<i64, String> {
    Ok(count(&verdicts_read(file)?, row, tries))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;

    const ROW: Row = Row {
        project: "p",
        owner: "agent",
        key: "k1",
        item: "",
    };

    fn line(verdict: &str, extra: &str) -> String {
        format!("{{\"project\":\"p\",\"owner\":\"agent\",\"key\":\"k1\",\"verdict\":\"{verdict}\"{extra}}}\n")
    }

    #[test]
    fn tries_count_failures_since_the_last_clear() {
        let log = line("failed", "")
            + &line("cleared", "")
            + &line("failed", "")
            + "torn{\n"
            + &line("picked", "");
        assert_eq!(count(&log, &ROW, 3), 2);
        let other = log.replace("\"k1\"", "\"k2\"");
        // NEGATIVE CONTROL: another row's verdicts spend none of this one's tries
        assert_eq!(count(&other, &ROW, 3), 3);
        assert_eq!(count(&(line("failed", "").repeat(5)), &ROW, 3), 0);
    }

    #[test]
    fn a_missing_log_leaves_every_try_and_one_that_does_not_read_leaves_none_said() {
        let d = Scratch::new("rowtries-fault");
        let file = d.join("verdicts.jsonl");
        assert_eq!(left_in(&file, &ROW, 3), Ok(3));
        std::fs::create_dir(&file).unwrap();
        assert!(left_in(&file, &ROW, 3).is_err());
    }

    #[test]
    fn a_hold_spends_every_try_and_the_items_own_end_is_not_a_try() {
        assert_eq!(count(&line("failed", ",\"hold\":true"), &ROW, 3), 0);
        let end = line("failed", ",\"reason\":\"queue item ar-1 ended failed\"");
        let it = Row {
            item: "ar-1",
            ..ROW
        };
        assert_eq!(count(&end, &it, 3), 3);
        // NEGATIVE CONTROL: with no item named, that failure is a try
        assert_eq!(count(&end, &ROW, 3), 2);
    }
}
