//! The fix tries a board row has left: DISPATCH_FIX_TRIES (dispatch_conf.rs) less the failures the
//! dispatch store's verdicts.jsonl holds since the row's last `cleared`, 0 once one of them holds it.
//! settle-after returns the items after a failed one only while its row has a try left
//! (settleafter.rs), and `agent-queue row-tries` prints it.

use super::addops::die;
use crate::dispatch_conf::{Conf, EX_CONFIG};
use crate::json::{self, Value};
use std::path::PathBuf;

const USAGE: &str = "usage: agent-queue row-tries <project> <owner> <key> [<item>]";

/// A row: its project, lane and key, and the item whose own end a try leaves out ("" for none).
struct Row<'a> {
    project: &'a str,
    owner: &'a str,
    key: &'a str,
    item: &'a str,
}

/// `tries` less the row's failed verdicts since its last cleared one, never below 0; 0 when one of
/// those holds it. A failure the item's own end wrote is not a try. A line that is not a JSON object
/// is skipped.
fn count(verdicts: &str, row: &Row, tries: i64) -> i64 {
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

/// The verdicts file: `$FLEET_DISPATCH_DIR`, else the agent store's `dispatch` dir.
fn verdicts_file() -> Result<PathBuf, String> {
    let dir = match std::env::var("FLEET_DISPATCH_DIR") {
        Ok(d) if !d.is_empty() => PathBuf::from(d),
        _ => agent_core::store::dir("dispatch").map_err(|e| e.to_string())?,
    };
    Ok(dir.join("verdicts.jsonl"))
}

/// The tries row `project`:`key` of lane `owner` has left, the failure `item`'s own end wrote left
/// out; every try with no verdicts file. Err names the conf or the store that could not be read.
pub fn left(project: &str, owner: &str, key: &str, item: &str) -> Result<i64, String> {
    let tries = Conf::load()?.whole("DISPATCH_FIX_TRIES")?;
    let row = Row {
        project,
        owner,
        key,
        item,
    };
    Ok(match std::fs::read(verdicts_file()?) {
        Ok(t) => count(&String::from_utf8_lossy(&t), &row, tries),
        Err(_) => tries,
    })
}

/// `agent-queue row-tries <project> <owner> <key> [<item>]`: exit 78 when it cannot be read.
pub fn row_tries(args: &[String]) -> i32 {
    let (row, item) = match args {
        [p, o, k] => ([p, o, k], ""),
        [p, o, k, i] => ([p, o, k], i.as_str()),
        _ => {
            die(USAGE);
            return 2;
        }
    };
    match left(row[0], row[1], row[2], item) {
        Ok(n) => {
            println!("{n}");
            0
        }
        Err(e) => {
            die(e);
            EX_CONFIG
        }
    }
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
        assert_eq!(count(&log, &ROW, 3), 2);
        let other = log.replace("\"k1\"", "\"k2\"");
        // NEGATIVE CONTROL: another row's verdicts spend none of this one's tries
        assert_eq!(count(&other, &ROW, 3), 3);
        assert_eq!(count(&(line("failed", "").repeat(5)), &ROW, 3), 0);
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
