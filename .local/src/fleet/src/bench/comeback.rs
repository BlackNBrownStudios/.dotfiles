//! Whether a merged red fix came back: the later items queued for its red (`later`, by red_fix's `instance`) and the word a fixed red queued again reads (`came_back`).

use super::reds::ep0;
use super::vals::s;
use super::R;
use fleet_base::json::Value;

/// How long after a fix its alert may be queued again and still be that fix settling: a rule keeps
/// firing for up to 1h after its cause clears (`keep_firing_for`). measured: in the 7 days to
/// 2026-12-31 the 7 such alert requeues came 0.5 to 0.8 h after the fix, the next alert one 19 h.
const ALERT_SETTLE_S: f64 = 3600.0; // mechanism: the rules' own keep_firing_for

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
