//! What a red queue item says is red, the same on every trip, and the merged fix it had before: fleet-bench's reds and
//! agent-land's comeback gate read one key here.

use crate::item_prs::prkeys;
use agent_core::md;
use fleet_base::clock;
use fleet_base::json::{head, Value};

/// `.title // .task // ""`, which must be text.
pub fn title(item: &Value) -> Result<&str, String> {
    let t = [item.at("title"), item.at("task")]
        .into_iter()
        .find(|v| v.truthy())
        .unwrap_or(&Value::Null);
    match t {
        Value::Null => Ok(""),
        Value::Str(s) => Ok(s),
        other => Err(format!("title {} is not text", other.to_json())),
    }
}

/// `{<title>: {area, name}}` for each of `titles` the row grammar (`agent_core::md`) reads as
/// `type(area): <name> ...` with a name word.
pub fn parsed(titles: &[String]) -> Value {
    let mut kv = Vec::new();
    for t in titles {
        let Some((_, area)) = md::row_type_area(t) else {
            continue;
        };
        let title = md::row_title(t);
        let name = title.split([' ', ',', ';']).next().unwrap_or("");
        if name.is_empty() {
            continue;
        }
        kv.push((
            t.clone(),
            Value::Obj(vec![
                ("area".into(), Value::Str(area.to_string())),
                ("name".into(), Value::Str(name.to_string())),
            ]),
        ));
    }
    Value::Obj(kv)
}

/// What a red's title says is red, the same on every trip: an alert with its host or workload (and
/// its kind, when alertmanager-fleet's key holds one), a log error with its signature, else `label` (a
/// watch, runner or unit by name). Never the `cause:` tag, which a watch gets anew on each trip
/// (ar-13085). A hand-worded alert title (`<name> <id>: why`) names the same instance as its key.
pub fn instance(title: &str, label: &str) -> String {
    if let Some(rest) = title.strip_prefix("check(alert): ") {
        let w: Vec<&str> = rest.split_whitespace().take(4).collect();
        let words = if w.get(3) == Some(&"firing") { 3 } else { 2 };
        let key = w[..words.min(w.len())].join(" ");
        return format!("alert {}", key.trim_end_matches(':'));
    }
    match title.strip_prefix("fix(logs): ") {
        Some(rest) => format!("logs {}", rest.split(':').next().unwrap_or(rest)),
        None => label.to_string(),
    }
}

/// A red title's short name: its area and name as PARSED (the row grammar) read them, else its first words.
pub fn label(title: &str, parsed: &Value) -> String {
    let name = parsed.at("name");
    if name.truthy() {
        format!("{} {}", parsed.at("area").text(), name.text())
    } else {
        head(title, 60).to_string()
    }
}

/// The `instance` of a queue item.
fn instance_of(item: &Value) -> Result<String, String> {
    let flat = title(item)?.replace('\n', " ");
    let all = parsed(std::slice::from_ref(&flat));
    Ok(instance(&flat, &label(&flat, all.at(&flat))))
}

/// How many days back a red's earlier fixes are read: fleet-bench's reds (its REDS_DAYS) and agent-land's comeback gate.
pub const DAYS: &str = "7"; // set-by: REDS_DAYS, in a hand run or a test

/// The newest of ITEMS that fixed the red ITEM is queued for and finished before ITEM was queued: tagged red,
/// merged, and naming a PR other than OWN (`owner/repo#N`, the PR that would land). None on a first fix.
pub fn earlier<'a>(
    item: &Value,
    items: &'a [Value],
    own: &str,
) -> Result<Option<&'a Value>, String> {
    let text = |i: &'a Value, k: &str| i.at(k).as_str().unwrap_or("");
    let queued = item.at("queued").as_str().and_then(clock::jq_epoch);
    let queued = queued.ok_or("the item has no queued time")?;
    let (mine, own) = (instance_of(item)?, own.to_lowercase());
    let mut newest: Option<(i64, &Value)> = None;
    for i in items {
        let red = text(i, "tags").split_whitespace().any(|t| t == "red");
        let Some(fin) = clock::jq_epoch(text(i, "finished")) else {
            continue;
        };
        if !red || text(i, "merged").is_empty() || fin >= queued {
            continue;
        }
        let prs = prkeys(i);
        let newer = newest.is_none_or(|(t, _)| fin > t);
        if newer && !prs.is_empty() && !prs.contains(&own) && instance_of(i)? == mine {
            newest = Some((fin, i));
        }
    }
    Ok(newest.map(|(_, i)| i))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json;

    #[test]
    fn a_title_parses_to_its_area_and_name_and_one_with_no_name_to_nothing() {
        let ts = ["check(red): b is red", "fix(watch): w1 down again"].map(String::from);
        assert_eq!(
            parsed(&ts).to_json(),
            r#"{"check(red): b is red":{"area":"red","name":"b"},"fix(watch): w1 down again":{"area":"watch","name":"w1"}}"#
        );
        let none = parsed(&["not a row".into(), "fix(watch):  ,lead".into()]);
        assert_eq!(
            none.to_json(),
            "{}",
            "not a row, and a text with no name word"
        );
        assert!(parsed(&[]).to_json() == "{}");
    }

    // the last three are titles the queue held: two worded by hand, and one whose key has no subject
    #[test]
    fn an_alerts_instance_is_its_name_subject_and_kind_however_its_title_goes_on() {
        for (title, want) in [
            ("Mem frigate firing since 2026-12-30", "Mem frigate"),
            ("Down ns/web Deployment firing", "Down ns/web Deployment"),
            (
                "CronFailed analysis: preempted by league-61",
                "CronFailed analysis",
            ),
            (
                "Mismatch trader-web still fires after",
                "Mismatch trader-web",
            ),
            ("CiJobQueued - firing, tripped since x", "CiJobQueued -"),
        ] {
            let got = instance(&format!("check(alert): {title}"), "alert label");
            assert_eq!(got, format!("alert {want}"));
        }
    }

    #[test]
    fn the_earlier_fix_is_the_newest_merged_red_of_the_same_instance_finished_before() {
        let row = |title: &str, tags: &str, merged: &str, finished: &str, pr: &str| {
            json::parse(&format!(
                r#"{{"title":"{title}","tags":"{tags}","merged":"{merged}","queued":"2026-12-28T00:00:00Z","finished":"{finished}","pr":"{pr}"}}"#
            ))
            .unwrap()
        };
        let item = json::parse(
            r#"{"title":"check(watch): chain-lag errored since today","tags":"red","queued":"2026-12-30T00:00:00Z"}"#,
        )
        .unwrap();
        let (t, day) = (
            "check(watch): chain-lag tripped since then",
            "2026-12-29T00:00:00Z",
        );
        let found = |rows: &[Value], own: &str| {
            earlier(&item, rows, own)
                .unwrap()
                .map(|i| i.at("pr").text())
        };
        let fix = row(t, "x red", "abc", day, "O/R#7");
        let older = row(t, "red", "abc", "2026-12-28T12:00:00Z", "O/R#5");
        let rows = [older.clone(), fix.clone(), older];
        assert_eq!(found(&rows, "o/r#9").as_deref(), Some("O/R#7"));
        assert_eq!(found(&rows, "O/r#7").as_deref(), Some("O/R#5"), "own PR");
        for (why, other) in [
            (
                "another red",
                row(
                    "check(watch): chain-lags tripped",
                    "red",
                    "abc",
                    day,
                    "o/r#7",
                ),
            ),
            ("no red tag", row(t, "redo", "abc", day, "o/r#7")),
            ("no merge", row(t, "red", "", day, "o/r#7")),
            (
                "finished after",
                row(t, "red", "abc", "2026-12-30T01:00:00Z", "o/r#7"),
            ),
            ("still open", row(t, "red", "abc", "", "o/r#7")),
            ("names no PR", row(t, "red", "abc", day, "7")),
        ] {
            assert_eq!(found(&[other], "o/r#9"), None, "{why}");
        }
    }
}
