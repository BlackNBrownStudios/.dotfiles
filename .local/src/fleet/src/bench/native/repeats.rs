//! repeat_start_share and repeat_starts_<class>: how many of the fleet's starts in the last 7 days were an item
//! going again, and why it went back (ar-12393). Each back is on the item that went back, in `backs:`
//! (`requeue/<class>@<UTC Z>` for a requeue of a started item, `return/<class>@<UTC Z>` for a return of one;
//! queue backs.rs backs_with), its class from lib/end-reasons.conf.
//!
//! A requeued item starts again as itself, keeping first_started, while a returned one's row starts again as a
//! new item, whose first start is that repeat. So the starts are the items first started in the window plus the
//! requeue backs, and the repeats are every back. `unclassed` is the requeue that named no class: the defect
//! repeat_starts_unclassed counts, its limit 0.

use super::conf;
use super::io::{self, Cache};
use crate::bench::{board, vals};
use fleet_base::clock;
use fleet_base::json::{self, Value};
use std::collections::BTreeMap;

/// The window, as the other counted-now KPIs read theirs.
const WINDOW_S: i64 = 7 * 86400; // mechanism: the KPI is a 7-day share, the window its limit was measured over (ar-12393)

/// The header keys read off the done items.
const KEYS: &str = "slug,started,first_started,backs";

/// The section's lines at `t`; each `?` when the queue did not read.
pub(super) fn counts(t: i64, cache: &Cache) -> String {
    let since = t - WINDOW_S;
    let mut done = io::words(&conf::get("BENCH_DONE_ITEMS_CMD"));
    let day = clock::local_day(since - 86400);
    done.extend(["--keys", KEYS, "--since", &day].map(String::from));
    let act = io::words(&conf::get("BENCH_ITEMS_CMD"));
    let read = |argv: &[String]| match cache.read(argv) {
        (0, text) => board::values_in(&text, "the queue").ok(),
        _ => None,
    };
    match (read(&done), read(&act)) {
        (Some(mut d), Some(a)) => {
            d.extend(a);
            lines(&d, &clock::utc_z(since))
        }
        _ => "repeat_start_share=?\nrepeat_starts=?\nrepeat_starts_unclassed=?\n".into(),
    }
}

/// The lines over `items`, each back and first start counted from `since` (UTC Z, as the stamps are).
fn lines(items: &[Value], since: &str) -> String {
    let (mut first, mut requeues) = (0usize, 0usize);
    let mut by: BTreeMap<String, usize> = BTreeMap::new();
    for it in items {
        let started = Some(it.str_at("first_started"))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| it.str_at("started"));
        if !started.is_empty() && started >= since {
            first += 1;
        }
        for back in it.str_at("backs").split_whitespace() {
            let Some((kind_class, at)) = back.rsplit_once('@') else {
                continue;
            };
            if at < since {
                continue;
            }
            let (kind, class) = kind_class
                .split_once('/')
                .unwrap_or(("requeue", kind_class));
            if kind == "requeue" {
                requeues += 1;
            }
            *by.entry(class.to_string()).or_default() += 1;
        }
    }
    let repeats: usize = by.values().sum();
    let starts = first + requeues;
    let share = if starts == 0 {
        "-".to_string()
    } else {
        json::num(vals::round2(repeats as f64 / starts as f64))
    };
    let mut out = format!(
        "repeat_start_share={share}\nrepeat_starts={repeats}\nrepeat_starts_unclassed={}\n",
        by.get("unclassed").copied().unwrap_or(0)
    );
    for (class, n) in by.iter().filter(|(c, _)| c.as_str() != "unclassed") {
        out.push_str(&format!("repeat_starts_{class}={n}\n"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(fields: &[(&str, &str)]) -> Value {
        Value::obj(
            fields
                .iter()
                .map(|(k, v)| (*k, Value::Str(v.to_string())))
                .collect(),
        )
    }

    #[test]
    fn repeats_are_every_back_and_starts_the_first_starts_and_requeues() {
        let since = "2026-12-23T00:00:00Z";
        let items = [
            // first started in the window, requeued twice: 3 starts, 2 repeats
            item(&[
                ("first_started", "2026-12-29T00:00:00Z"),
                ("started", "2026-12-30T00:00:00Z"),
                (
                    "backs",
                    "requeue/fix-ci@2026-12-29T01:00:00Z requeue/unclassed@2026-12-29T02:00:00Z",
                ),
            ]),
            // returned shaped: its row's next item is the repeat start, counted as that item's first start
            item(&[
                ("started", "2026-12-29T00:00:00Z"),
                ("backs", "return/shaped@2026-12-29T00:10:00Z"),
            ]),
            item(&[("started", "2026-12-29T01:00:00Z")]),
            // a back before the window, and an item first started before it
            item(&[
                ("first_started", "2026-12-01T00:00:00Z"),
                ("backs", "requeue/land@2026-12-02T00:00:00Z"),
            ]),
        ];
        assert_eq!(
            lines(&items, since),
            "repeat_start_share=0.6\nrepeat_starts=3\nrepeat_starts_unclassed=1\nrepeat_starts_fix-ci=1\nrepeat_starts_shaped=1\n"
        );
        assert_eq!(
            lines(&[], since),
            "repeat_start_share=-\nrepeat_starts=0\nrepeat_starts_unclassed=0\n"
        );
    }
}
