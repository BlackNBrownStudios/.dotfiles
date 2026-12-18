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

/// An `ask:<id>` hold on a live ask (queue/hold.rs `hold_for`): how a blocked item waits since
/// stateless-frog, released by the ask's answer. A dead one never releases, so it still counts.
fn ask_wait(hold: &str) -> bool {
    hold.starts_with("ask:") && !hold.contains(", dead: ")
}

/// `held`: each queued item whose `hold` names a pending gate, which belongs on its board row.
pub fn gate_held(items: &[Value]) -> R<Option<String>> {
    let mut hits = Vec::new();
    for it in items {
        let hold = text(it, "hold")?;
        if text(it, "state")? == "queued" && !hold.is_empty() && !desk_turn(hold) && !ask_wait(hold)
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
    fn held_names_a_pending_gate_and_passes_a_desk_turn() {
        let it = items(&[
            r#"{"slug":"f","state":"queued","hold":"after up"}"#,
            r#"{"slug":"d","state":"queued","hold":"hold:pr (behind x)"}"#,
            r#"{"slug":"a","state":"queued","hold":"hold:pr (desk:auth waits on y)"}"#,
            r#"{"slug":"r","state":"running","hold":"after up"}"#,
            r#"{"slug":"c","state":"queued"}"#,
        ]);
        assert_eq!(
            gate_held(&it).unwrap().as_deref(),
            Some("1 queued with a pending gate, which belongs on its board row: f (after up)")
        );
        assert_eq!(gate_held(&it[1..]).unwrap(), None);
        assert!(gate_held(&items(&[r#"{"slug":"x","state":"queued","hold":3}"#])).is_err());
    }

    #[test]
    fn held_passes_a_live_ask_hold_and_counts_a_dead_one() {
        let it = items(&[
            r#"{"slug":"k","state":"queued","hold":"ask:k1=yes+no (pending)"}"#,
            r#"{"slug":"g","state":"queued","hold":"rbw:infra/key (not in rbw)"}"#,
            r#"{"slug":"z","state":"queued","hold":"ask:k2 (answered), dead: that ask is closed"}"#,
        ]);
        assert_eq!(gate_held(&it[..1]).unwrap(), None);
        assert_eq!(
            gate_held(&it).unwrap().as_deref(),
            Some("2 queued with a pending gate, which belongs on its board row: g (rbw:infra/key (not in rbw)), z (ask:k2 (answered), dead: that ask is closed)")
        );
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
