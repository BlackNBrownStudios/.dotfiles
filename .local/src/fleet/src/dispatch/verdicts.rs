//! The fix tries a row has left (settle.sh's cmd_row_tries, the `row-tries` verb, plan P127).

use crate::json::{self, Value};

/// A row: its project, lane and key, and the item whose own end a try leaves out ("" for none).
pub struct Row<'a> {
    pub project: &'a str,
    pub owner: &'a str,
    pub key: &'a str,
    pub item: &'a str,
}

/// `tries` less the row's failed verdicts since its last cleared one, never below 0; 0 when one of
/// those holds it. A failure the item's own end wrote is not a try. A line that is not a JSON object
/// is skipped.
pub fn row_tries(verdicts: &str, row: &Row, tries: i64) -> i64 {
    let is = |v: &Value, k: &str, want: &str| v.at(k).as_str() == Some(want);
    let mine: Vec<Value> = verdicts
        .lines()
        .filter_map(json::parse)
        .filter(|v| matches!(v, Value::Obj(_)))
        .filter(|v| {
            is(v, "project", row.project) && is(v, "owner", row.owner) && is(v, "key", row.key)
        })
        .filter(|v| is(v, "verdict", "failed") || is(v, "verdict", "cleared"))
        .collect();
    let after = mine
        .iter()
        .rposition(|v| is(v, "verdict", "cleared"))
        .map_or(0, |c| c + 1);
    let own_end = format!("queue item {} ended", row.item);
    let failed: Vec<&Value> = mine[after..]
        .iter()
        .filter(|v| is(v, "verdict", "failed"))
        .filter(|v| {
            row.item.is_empty() || !v.at("reason").as_str().unwrap_or("").starts_with(&own_end)
        })
        .collect();
    if failed
        .iter()
        .any(|v| matches!(v.at("hold"), Value::Bool(true)))
    {
        return 0;
    }
    (tries - failed.len() as i64).max(0)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(row_tries(&log, &ROW, 3), 2);
        let other = log.replace("\"k1\"", "\"k2\"");
        // NEGATIVE CONTROL: another row's verdicts spend none of this one's tries
        assert_eq!(row_tries(&other, &ROW, 3), 3);
        assert_eq!(row_tries(&(line("failed", "").repeat(5)), &ROW, 3), 0);
    }

    #[test]
    fn a_hold_spends_every_try_and_the_items_own_end_is_not_a_try() {
        assert_eq!(row_tries(&line("failed", ",\"hold\":true"), &ROW, 3), 0);
        let end = line("failed", ",\"reason\":\"queue item ar-1 ended failed\"");
        let it = Row {
            item: "ar-1",
            ..ROW
        };
        assert_eq!(row_tries(&end, &it, 3), 3);
        // NEGATIVE CONTROL: with no item named, that failure is a try
        assert_eq!(row_tries(&end, &ROW, 3), 2);
    }
}
