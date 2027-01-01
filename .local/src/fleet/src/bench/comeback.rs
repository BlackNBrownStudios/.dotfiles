//! Whether a merged red fix came back: what a red's title names on every trip (`instance`), the
//! later items queued for it (`later`), and the word a fixed red queued again reads (`came_back`).

use super::items::prkeys;
use super::reds::{ep0, key, parsed, tagged, title};
use super::vals::s;
use super::R;
use fleet_base::json::{head, Value};

/// How long after a fix its alert may be queued again and still be that fix settling: a rule keeps
/// firing for up to 1h after its cause clears (`keep_firing_for`). measured: in the 7 days to
/// 2026-12-31 the 7 such alert requeues came 0.5 to 0.8 h after the fix, the next alert one 19 h.
const ALERT_SETTLE_S: f64 = 3600.0; // mechanism: the rules' own keep_firing_for

/// What a red's title says is red, the same on every trip: an alert with its host or workload (and
/// its kind, when alertmanager-fleet's key holds one), a log error with its signature, else `label` (a
/// watch, runner or unit by name). Never the `cause:` tag, which a watch gets anew on each trip
/// (ar-13085). A hand-worded alert title (`<name> <id>: why`) names the same instance as its key.
pub(super) fn instance(title: &str, label: &str) -> String {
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
pub(super) fn label(title: &str, parsed: &Value) -> R<String> {
    let name = key(parsed, "name")?;
    Ok(if name.truthy() {
        format!("{} {}", key(parsed, "area")?.text(), name.text())
    } else {
        head(title, 60).to_string()
    })
}

/// The `instance` of a queue item.
fn instance_of(item: &Value) -> R<String> {
    let flat = title(item)?.replace('\n', " ");
    let all = parsed(std::slice::from_ref(&flat));
    Ok(instance(&flat, &label(&flat, all.at(&flat))?))
}

/// The newest of ITEMS that fixed the red ITEM is queued for and finished before ITEM was queued: tagged red,
/// merged, and naming a PR other than OWN (`owner/repo#N`, the PR that would land). None on a first fix.
pub(crate) fn earlier_fix<'a>(item: &Value, items: &'a [Value], own: &str) -> R<Option<&'a Value>> {
    let (mine, queued) = (instance_of(item)?, ep0(item, "queued")?);
    let own = own.to_lowercase();
    let mut newest: Option<(f64, &Value)> = None;
    for i in items {
        if !tagged(i, "red")? || i.at("merged").as_str().unwrap_or("").is_empty() {
            continue;
        }
        let (fin, prs) = (ep0(i, "finished")?, prkeys(i));
        let before = fin > 0.0 && fin < queued && newest.is_none_or(|(t, _)| fin > t);
        if before && !prs.is_empty() && !prs.contains(&own) && instance_of(i)? == mine {
            newest = Some((fin, i));
        }
    }
    Ok(newest.map(|(_, i)| i))
}

/// A fixed red queued again after the fix finished came back, whether or not it is red at this
/// moment (#4907), unless the fix was only settling (`settling`): that one lagged.
pub(super) fn came_back(reds: &mut [Value]) -> R<()> {
    let mut again = Vec::with_capacity(reds.len());
    for i in reds.iter() {
        let later = later(i, reds)?;
        again.push(if *i.at("outcome") != s("fixed") || later.is_empty() {
            None
        } else if settling(i, &later, reds)? {
            Some("lagged")
        } else {
            Some("came back")
        });
    }
    for (r, word) in reds.iter_mut().zip(again) {
        if let (Some(word), Value::Obj(kv)) = (word, r) {
            if let Some((_, o)) = kv.iter_mut().find(|(k, _)| k == "outcome") {
                *o = s(word);
            }
        }
    }
    Ok(())
}

/// Whether alert fix `i` was only settling when it was queued again: every `later` item was queued
/// within ALERT_SETTLE_S of it and closed with no fix of its own.
fn settling(i: &Value, later: &[usize], reds: &[Value]) -> R<bool> {
    let settled = ep0(i, "finished")? + ALERT_SETTLE_S;
    let mut all = i.at("instance").text().starts_with("alert ");
    for j in later.iter().map(|n| &reds[*n]) {
        let empty = [s("cleared"), s("cancelled")].contains(j.at("outcome"));
        all = all && empty && ep0(j, "queued")? <= settled;
    }
    Ok(all)
}

/// The indexes of the items queued for the same red (`instance`) after a finished red fix `i` finished.
pub(super) fn later(i: &Value, reds: &[Value]) -> R<Vec<usize>> {
    let fin = ep0(i, "finished")?;
    let mut out = Vec::new();
    if fin > 0.0 {
        for (n, j) in reds.iter().enumerate() {
            if j.at("instance") == i.at("instance") && ep0(j, "queued")? > fin {
                out.push(n);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json;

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
            earlier_fix(&item, rows, own)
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

    #[test]
    fn an_alert_queued_again_while_its_fix_settles_lagged() {
        let word = |instance: &str, outcome: &str, queued: &str| {
            let row = |outcome: &str, queued: &str, finished: &str| {
                json::parse(&format!(
                    r#"{{"instance":"{instance}","outcome":"{outcome}","queued":"2026-12-08T{queued}:00Z","finished":"2026-12-08T{finished}:00Z"}}"#
                ))
                .unwrap()
            };
            let mut rows = [
                row("fixed", "10:00", "11:00"),
                row(outcome, queued, "13:00"),
            ];
            came_back(&mut rows).unwrap();
            rows[0].at("outcome").text()
        };
        assert_eq!(word("alert Mem frigate", "cleared", "11:40"), "lagged");
        assert_eq!(word("alert Mem frigate", "cancelled", "11:40"), "lagged");
        // NEGATIVE CONTROLS: past the hour, one still in hand, one that took a fix of its own, and a
        // watch, whose probe reads the fix at once
        for (instance, outcome, queued) in [
            ("alert Mem frigate", "cleared", "12:40"),
            ("alert Mem frigate", "fixing", "11:40"),
            ("alert Mem frigate", "fixed", "11:40"),
            ("watch w", "cleared", "11:40"),
        ] {
            let got = word(instance, outcome, queued);
            assert_eq!(got, "came back", "{instance} {outcome} {queued}");
        }
    }
}
