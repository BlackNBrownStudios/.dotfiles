//! The two hold checks of `fleet-bench pipeline --check` over the active queue items (chain.sh's
//! `pipeline_check`): `held`, a queued item with a pending gate past a desk turn, and `ask-hold`, a
//! queued item a pending ask names as its task with no `ask:<id>` tag holding it. Each gives the
//! one line the check prints, or None when it passes.

use crate::ask::list::COLUMNS;
use crate::bench::R;
use crate::json::Value;

/// "<n> <what>: <the first five, comma-joined>", or None for none.
fn line(hits: Vec<String>, what: &str) -> Option<String> {
    (!hits.is_empty()).then(|| {
        let n = hits.len();
        format!("{n} {what}: {}", hits[..n.min(5)].join(", "))
    })
}

fn text<'a>(it: &'a Value, key: &str) -> R<&'a str> {
    match it.at(key) {
        Value::Null => Ok(""),
        Value::Str(s) => Ok(s),
        v => Err(format!("{key} {} is not a string", v.to_json())),
    }
}

/// `^hold:[^ ]+ \((behind |desk:auth waits)`: a desk turn or a hold behind another item, which the
/// queue clears itself.
fn desk_turn(hold: &str) -> bool {
    let Some((gate, rest)) = hold.strip_prefix("hold:").and_then(|h| h.split_once(' ')) else {
        return false;
    };
    !gate.is_empty() && (rest.starts_with("(behind ") || rest.starts_with("(desk:auth waits"))
}

/// `^at:YYYY-MM-DDTHH:MM$` at or before `near` (local times both, so string order is time order): work
/// about to start, which stays queued (fleet-dispatch held-rows.sh HELD_AT_NEAR_H); one further out
/// waits on its row.
fn near_at(hold: &str, near: &str) -> bool {
    let Some(t) = hold.strip_prefix("at:") else {
        return false;
    };
    let b = t.as_bytes();
    let shape = b.len() == 16
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            10 => *c == b'T',
            13 => *c == b':',
            _ => c.is_ascii_digit(),
        });
    shape && t <= near
}

/// `held`: each queued item whose `hold` names a pending gate, which belongs on its board row. A job
/// item is not one: its command is its record, which no row can carry, so it waits queued on its
/// gate (agent-queue add admits it held; agent-land's timed After deploy: steps are jobs). Nor is an
/// `at:` hold up to `near` (a local `YYYY-MM-DDTHH:MM`, HELD_AT_NEAR_H out): the reap returns only a farther one.
pub fn gate_held(items: &[Value], near: &str) -> R<Option<String>> {
    let mut hits = Vec::new();
    for it in items {
        let hold = text(it, "hold")?;
        if text(it, "state")? == "queued"
            && !hold.is_empty()
            && !desk_turn(hold)
            && !near_at(hold, near)
            && text(it, "mode")? != "job"
        {
            hits.push(format!("{} ({hold})", text(it, "slug")?));
        }
    }
    Ok(line(
        hits,
        "queued with a pending gate, which belongs on its board row",
    ))
}

/// `ask-hold`: each queued item a pending ask (a row of `agent-ask list --all`, by
/// `ask::list::COLUMNS`) names as its task, with no `ask:<id>` or `ask:<id>=...` tag. A running or
/// review item with a pending ask is a live session waiting, so only queued items count.
pub fn ask_unheld(items: &[Value], asks: &str) -> R<Option<String>> {
    let col = |name| {
        COLUMNS
            .iter()
            .position(|c| *c == name)
            .expect("an ask list column")
    };
    let (id, status, task) = (col("id"), col("status"), col("task"));
    let pending: Vec<(&str, &str)> = asks
        .lines()
        .map(|l| l.split('\t').collect::<Vec<_>>())
        .filter(|f| f.len() > task && f[status] == "pending" && !f[task].is_empty())
        .map(|f| (f[id], f[task]))
        .collect();
    let mut hits = Vec::new();
    for it in items {
        if text(it, "state")? != "queued" {
            continue;
        }
        let (slug, tags) = (text(it, "slug")?, text(it, "tags")?);
        for (k, _) in pending.iter().filter(|(_, t)| *t == slug) {
            let tag = format!("ask:{k}");
            let held = tags
                .split(' ')
                .any(|t| t == tag || t.starts_with(&format!("{tag}=")));
            if !held {
                hits.push(format!("{slug} (ask {k})"));
            }
        }
    }
    Ok(line(
        hits,
        "queued that a pending ask names but no ask:<id> tag holds",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;

    fn items(lines: &[&str]) -> Vec<Value> {
        lines.iter().map(|l| parse(l).unwrap()).collect()
    }

    fn ask(id: &str, status: &str, task: &str) -> String {
        let mut f = vec![""; COLUMNS.len()];
        f[0] = id;
        f[3] = status;
        f[7] = task;
        f.join("\t") + "\n"
    }

    #[test]
    fn held_names_a_pending_gate_and_passes_a_desk_turn_a_job_and_a_near_at() {
        let it = items(&[
            r#"{"slug":"f","state":"queued","hold":"after up"}"#,
            r#"{"slug":"d","state":"queued","hold":"hold:pr (behind x)"}"#,
            r#"{"slug":"a","state":"queued","hold":"hold:pr (desk:auth waits on y)"}"#,
            r#"{"slug":"r","state":"running","hold":"after up"}"#,
            r#"{"slug":"c","state":"queued"}"#,
            r#"{"slug":"j","state":"queued","mode":"job","hold":"at:2099-01-01T00:00"}"#,
            r#"{"slug":"n","state":"queued","hold":"at:2026-12-20T09:30"}"#,
            r#"{"slug":"e","state":"queued","hold":"at:2026-12-20T10:00"}"#,
        ]);
        let near = "2026-12-20T10:00";
        assert_eq!(
            gate_held(&it, near).unwrap().as_deref(),
            Some("1 queued with a pending gate, which belongs on its board row: f (after up)")
        );
        assert_eq!(gate_held(&it[1..], near).unwrap(), None);
        assert!(gate_held(&items(&[r#"{"slug":"x","state":"queued","hold":3}"#]), near).is_err());
    }

    #[test]
    fn an_at_hold_past_the_near_bound_or_not_a_time_is_held() {
        let it = items(&[
            r#"{"slug":"far","state":"queued","hold":"at:2026-12-20T10:01"}"#,
            r#"{"slug":"odd","state":"queued","hold":"at:tomorrow"}"#,
            r#"{"slug":"short","state":"queued","hold":"at:2026-12-20"}"#,
        ]);
        let got = gate_held(&it, "2026-12-20T10:00").unwrap().unwrap();
        assert!(got.starts_with("3 queued with a pending gate"), "{got}");
        assert!(got.contains("far (at:2026-12-20T10:01)"), "{got}");
    }

    #[test]
    fn ask_hold_names_a_queued_item_its_ask_does_not_hold() {
        let asks = [
            ask("k1", "pending", "a"),
            ask("k2", "pending", "b"),
            ask("k3", "pending", "c"),
            ask("k4", "pending", "d"),
            ask("k5", "answered", "e"),
            ask("k6", "pending", "r"),
        ]
        .concat();
        let it = items(&[
            r#"{"slug":"a","state":"queued","tags":"x"}"#,
            r#"{"slug":"b","state":"queued","tags":"ask:k20"}"#,
            r#"{"slug":"c","state":"queued","tags":"y ask:k3"}"#,
            r#"{"slug":"d","state":"queued","tags":"ask:k4=yes|no"}"#,
            r#"{"slug":"e","state":"queued"}"#,
            r#"{"slug":"r","state":"running"}"#,
        ]);
        assert_eq!(
            ask_unheld(&it, &asks).unwrap().as_deref(),
            Some("2 queued that a pending ask names but no ask:<id> tag holds: a (ask k1), b (ask k2)")
        );
        assert_eq!(ask_unheld(&it[2..], &asks).unwrap(), None);
        assert_eq!(ask_unheld(&it, "").unwrap(), None);
    }

    #[test]
    fn a_long_list_names_the_first_five() {
        let asks: String = (0..7)
            .map(|n| ask(&format!("k{n}"), "pending", &format!("s{n}")))
            .collect();
        let lines: Vec<String> = (0..7)
            .map(|n| format!(r#"{{"slug":"s{n}","state":"queued"}}"#))
            .collect();
        let it = items(&lines.iter().map(String::as_str).collect::<Vec<_>>());
        let got = ask_unheld(&it, &asks).unwrap().unwrap();
        assert!(got.starts_with("7 queued that"), "{got}");
        assert!(got.ends_with("s4 (ask k4)"), "{got}");
    }
}
