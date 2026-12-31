//! The line under `fleet-bench chain`'s table that names each landed_unverified epic with its last
//! verify check and its open epic-spent ask (ar-11962), so an epic that has neither is seen at once
//! and is the one reconcile_epics queues a check for (dispatch reapepics.rs).

use super::notes::few;
use crate::ask::list::COLUMNS;
use fleet_base::json::Value;

/// The newest verify item of the epic at its done count: `verify-<id>-<done>` or its `-t<N>` tries.
fn last_check<'a>(items: &'a [Value], id: &str, done: &str) -> Option<&'a Value> {
    let base = format!("verify-{id}-{done}");
    let try_of = |slug: &str| -> Option<u32> {
        if slug == base {
            return Some(1);
        }
        slug.strip_prefix(&format!("{base}-t"))?.parse().ok()
    };
    items
        .iter()
        .filter_map(|i| try_of(&i.at("slug").text()).map(|n| (n, i)))
        .max_by_key(|(n, _)| *n)
        .map(|(_, i)| i)
}

/// The id of a pending ask whose question opens "Epic <id> (" , the one dispatch epicask.rs spent posts.
fn open_ask(asks: &str, id: &str) -> Option<String> {
    let col = |n| COLUMNS.iter().position(|c| *c == n);
    let (ci, cs, cq) = (col("id")?, col("status")?, col("question")?);
    let head = format!("Epic {id} (");
    asks.lines()
        .map(|l| l.split('\t').collect::<Vec<_>>())
        .find(|f| {
            f.len() > cq && (f[cs] == "pending" || f[cs] == "answered") && f[cq].starts_with(&head)
        })
        .map(|f| f[ci].to_string())
}

/// `landed_unverified: <project>:<id> (<last check>, <ask>), ...`; none with no epic landed. An epic
/// with no check and no ask reads `UNCHECKED`: nothing is working it.
pub fn line(epics: &[Value], items: &[Value], asks: &str) -> Option<String> {
    let mut rows: Vec<String> = epics
        .iter()
        .map(|e| {
            let (id, done) = (e.at("id").text(), e.at("done").text());
            let check = last_check(items, &id, &done);
            let ask = open_ask(asks, &id);
            let c = check.map(|i| {
                let s = |k: &str| i.at(k).as_str().unwrap_or("").to_string();
                let (st, ok) = (s("state"), s("status"));
                format!(
                    "{} {st}{}",
                    i.at("slug").text(),
                    if ok.is_empty() {
                        String::new()
                    } else {
                        format!(" {ok}")
                    }
                )
            });
            let detail = match (c, ask) {
                (None, None) => "no check, no ask: UNCHECKED".to_string(),
                (c, a) => format!(
                    "{}, {}",
                    c.unwrap_or_else(|| "no check".into()),
                    a.map_or("no ask".into(), |a| format!("ask {a}"))
                ),
            };
            format!("{}:{id} ({detail})", e.at("project").text())
        })
        .collect();
    // the unchecked first, so `few` never cuts them off
    rows.sort_by_key(|r| !r.ends_with("UNCHECKED)"));
    (!rows.is_empty()).then(|| format!("landed_unverified: {}", few(&rows)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json::parse;

    fn v(s: &str) -> Value {
        parse(s).unwrap()
    }

    fn ask(id: &str, status: &str, q: &str) -> String {
        let mut f = vec![""; COLUMNS.len()];
        let at = |n| COLUMNS.iter().position(|c| *c == n).unwrap();
        f[at("id")] = id;
        f[at("status")] = status;
        f[at("question")] = q;
        f.join("\t") + "\n"
    }

    #[test]
    fn each_epic_names_its_last_check_and_open_ask_and_flags_neither() {
        let epics = [
            v(r#"{"id":"a-1","project":"p","done":3}"#),
            v(r#"{"id":"a-2","project":"p","done":2}"#),
            v(r#"{"id":"a-3","project":"q","done":1}"#),
        ];
        let items = [
            v(r#"{"slug":"verify-a-1-3","state":"done","status":"failed"}"#),
            v(r#"{"slug":"verify-a-1-3-t2","state":"done","status":"ok"}"#),
            v(r#"{"slug":"verify-a-2-2","state":"running"}"#),
            v(r#"{"slug":"verify-a-1-30","state":"done","status":"ok"}"#),
        ];
        let asks = ask(
            "Zz9",
            "pending",
            "Epic a-1 (3 leaves landed) has no check left",
        ) + &ask(
            "Old",
            "resumed",
            "Epic a-3 (1 leaves landed) has no check left",
        );
        assert_eq!(
            line(&epics, &items, &asks).unwrap(),
            "landed_unverified: q:a-3 (no check, no ask: UNCHECKED), p:a-1 (verify-a-1-3-t2 done ok, ask Zz9), p:a-2 (verify-a-2-2 running, no ask)"
        );
        assert_eq!(line(&[], &items, &asks), None);
    }
}
