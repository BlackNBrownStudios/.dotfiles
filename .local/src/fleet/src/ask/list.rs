//! `agent-ask list`: one TSV row per ask, the contract the questions panel, the hub and agent-web
//! read. The columns are append-only: a reader indexes them, and an old one must still parse.

use agent_core::asks::{files, Ask, Scope};
use fleet_base::clock;
use std::path::Path;

/// The row's columns, in order (append new ones at the end only). `parked_until` is filled only
/// while the ask is parked, so no reader compares it with the clock.
pub const COLUMNS: [&str; 36] = [
    "id",
    "project",
    "profile",
    "status",
    "kind",
    "question",
    "options",
    "task",
    "answered_at",
    "resumed_at",
    "recommend",
    "created",
    "session",
    "closed_at",
    "closed_reason",
    "claude_session",
    "judge",
    "answered_by",
    "option_notes",
    "context",
    "recommend_why",
    "judge_rule",
    "judge_reason",
    "answer_note",
    "assume_at",
    "resume",
    "parked_until",
    "delivery",
    "delivery_note",
    "answer",
    "delivery_answer",
    "previews",
    "audit_of",
    "judge_level",
    "machine_wait",
    "batch_taken",
];

/// Which asks a listing keeps.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Want {
    /// Every ask.
    #[default]
    Any,
    /// Pending and not parked: what needs the human.
    Pending,
    /// Pending and parked.
    Parked,
    /// Pending, parked or not.
    Open,
    Answered,
}

#[derive(Default)]
pub struct Filter {
    pub want: Want,
    /// Add the answered asks whose delivery has not gone out (queued, delivering) or failed
    /// unread to the rows `want` picks, or list just those when `want` is `Any`.
    pub undelivered: bool,
    /// Keep an answered ask only from this day (`YYYY-MM-DD`, compared as a string) on.
    pub cutoff: Option<String>,
}

/// The day `since` (`14d`, or `14`) reaches back to from `now`, local time; None for a value that
/// is not a whole number of days, as `date -d` refused one.
pub fn cutoff(since: &str, now: i64) -> Option<String> {
    let n: i64 = since.strip_suffix('d').unwrap_or(since).parse().ok()?;
    (n >= 0).then(|| clock::local_day(now - n * 86_400))
}

/// The row of `ask`, or None when the filter drops it.
pub fn row(ask: &Ask, f: &Filter, now: u64) -> Option<String> {
    let status = ask.get("status");
    let parked = status == "pending" && ask.parked(now);
    let undelivered = f.undelivered
        && status == "answered"
        && matches!(ask.get("delivery"), "queued" | "delivering" | "failed");
    if !undelivered {
        let drop = match f.want {
            Want::Any => f.undelivered,
            Want::Pending => status != "pending" || parked,
            Want::Parked => !parked,
            Want::Open => status != "pending",
            Want::Answered => status != "answered",
        };
        if drop {
            return None;
        }
    }
    let answered = ask.get("answered_at");
    if let (Some(cut), false) = (&f.cutoff, answered.is_empty()) {
        let day = answered.split('T').next().unwrap_or(answered);
        if day < cut.as_str() {
            return None;
        }
    }
    let cells: Vec<&str> = COLUMNS
        .iter()
        .map(|k| {
            if *k == "machine_wait" {
                if ask.machine_wait() && !ask.check_late() {
                    "true"
                } else {
                    "false"
                }
            } else if *k == "parked_until" && !parked {
                ""
            } else {
                ask.get(k)
            }
        })
        .collect();
    Some(cells.join("\t"))
}

/// Whether the daily Decisions batch carries the ask on this `rows` line: one the judge levelled
/// below critical that is no audit, of any kind and any rule (hub-core `Ask::batchable`). An
/// approval and one that takes something away are listed, then answered by name (`batch --take`
/// skips them, ar-12410).
pub fn batched(row: &str) -> bool {
    let c: Vec<&str> = row.split('\t').collect();
    let col = |i: usize| c.get(i).copied().unwrap_or("");
    col(32).is_empty() && matches!(col(33), "self" | "repo" | "fleet")
}

/// The rows of every ask in `scope` under `root` that `f` keeps, one per file.
pub fn rows(root: &Path, scope: Scope, f: &Filter, now: u64) -> Vec<String> {
    files(root, scope)
        .iter()
        .filter_map(|p| Ask::read(p))
        .filter_map(|a| row(&a, f, now))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000;

    fn ask(extra: &str) -> Ask {
        Ask::parse(&format!("id: A1\nproject: demo\nquestion: ok?\n{extra}"))
    }

    fn keep(a: &Ask, f: &Filter) -> bool {
        row(a, f, NOW).is_some()
    }

    fn want(w: Want) -> Filter {
        Filter {
            want: w,
            ..Filter::default()
        }
    }

    #[test]
    fn a_row_has_every_column_in_order_with_the_first_value_of_a_key() {
        let r = row(
            &ask("status: pending\nquestion: later\n"),
            &Filter::default(),
            NOW,
        )
        .unwrap();
        let cells: Vec<&str> = r.split('\t').collect();
        assert_eq!(cells.len(), COLUMNS.len());
        assert_eq!(
            (cells[0], cells[1], cells[3], cells[5]),
            ("A1", "demo", "pending", "ok?")
        );
        assert!(cells[2].is_empty() && cells[33].is_empty());
    }

    #[test]
    fn a_machine_wait_column_uses_the_store_test() {
        let f = Filter::default();
        let text = "kind: gate\nstatus: pending\ncheck: true\nhost: worker\n";
        let machine = row(&ask(text), &f, NOW).unwrap();
        assert_eq!(machine.split('\t').nth(34), Some("true"));
        let hands = row(
            &ask(&format!("{text}judge_type: human_physical_action\n")),
            &f,
            NOW,
        )
        .unwrap();
        assert_eq!(hands.split('\t').nth(34), Some("false"));
        let late = row(&ask(&format!("{text}check_late: true\n")), &f, NOW).unwrap();
        assert_eq!(late.split('\t').nth(34), Some("false"));
    }

    /// fleet-bench, the hub and agent-web cut by number, so a column never moves.
    #[test]
    fn the_columns_readers_cut_by_number_stay_in_place() {
        assert_eq!(COLUMNS.len(), 36);
        for (n, name) in [
            (1, "id"),
            (2, "project"),
            (4, "status"),
            (9, "answered_at"),
            (10, "resumed_at"),
            (12, "created"),
            (13, "session"),
            (16, "claude_session"),
            (19, "option_notes"),
            (20, "context"),
            (21, "recommend_why"),
            (22, "judge_rule"),
            (23, "judge_reason"),
            (24, "answer_note"),
            (25, "assume_at"),
            (27, "parked_until"),
            (32, "previews"),
            (33, "audit_of"),
            (34, "judge_level"),
            (35, "machine_wait"),
            (36, "batch_taken"),
        ] {
            assert_eq!(COLUMNS[n - 1], name, "column {n}");
        }
    }

    #[test]
    fn pending_parked_and_open_split_on_the_park_date() {
        let pending = ask("status: pending\n");
        let parked = ask("status: pending\nparked_until: 2999-01-01T00:00:00Z\n");
        let lapsed = ask("status: pending\nparked_until: 2000-01-01T00:00:00Z\n");
        let answered = ask("status: answered\nparked_until: 2999-01-01T00:00:00Z\n");
        let kept = |w| [&pending, &parked, &lapsed, &answered].map(|a| keep(a, &want(w)));
        assert_eq!(kept(Want::Any), [true; 4]);
        assert_eq!(kept(Want::Pending), [true, false, true, false]);
        assert_eq!(kept(Want::Parked), [false, true, false, false]);
        assert_eq!(kept(Want::Open), [true, true, true, false]);
        assert_eq!(kept(Want::Answered), [false, false, false, true]);
    }

    #[test]
    fn parked_until_shows_only_while_it_is_ahead_and_the_ask_is_pending() {
        let col = COLUMNS.iter().position(|c| *c == "parked_until").unwrap();
        let cell = |a: &Ask| {
            row(a, &Filter::default(), NOW)
                .unwrap()
                .split('\t')
                .nth(col)
                .unwrap()
                .to_string()
        };
        assert_eq!(
            cell(&ask(
                "status: pending\nparked_until: 2999-01-01T00:00:00Z\n"
            )),
            "2999-01-01T00:00:00Z"
        );
        assert_eq!(
            cell(&ask(
                "status: pending\nparked_until: 2000-01-01T00:00:00Z\n"
            )),
            ""
        );
        assert_eq!(
            cell(&ask(
                "status: answered\nparked_until: 2999-01-01T00:00:00Z\n"
            )),
            ""
        );
    }

    #[test]
    fn undelivered_adds_the_answered_asks_whose_delivery_has_not_gone_out() {
        let queued = ask("status: answered\ndelivery: queued\n");
        let sent = ask("status: answered\ndelivery: sent\n");
        let pending = ask("status: pending\n");
        let alone = Filter {
            undelivered: true,
            ..Filter::default()
        };
        assert_eq!(
            [&queued, &sent, &pending].map(|a| keep(a, &alone)),
            [true, false, false]
        );
        let with = Filter {
            want: Want::Pending,
            undelivered: true,
            ..Filter::default()
        };
        assert_eq!(
            [&queued, &sent, &pending].map(|a| keep(a, &with)),
            [true, false, true]
        );
        for d in ["delivering", "failed"] {
            assert!(
                keep(&ask(&format!("status: answered\ndelivery: {d}\n")), &alone),
                "{d}"
            );
        }
    }

    #[test]
    fn since_drops_an_answer_older_than_the_cutoff_and_keeps_an_unanswered_ask() {
        let f = Filter {
            cutoff: Some("2026-12-01".into()),
            ..Filter::default()
        };
        assert!(!keep(
            &ask("status: answered\nanswered_at: 2026-11-30T23:59:00-0800\n"),
            &f
        ));
        assert!(keep(
            &ask("status: answered\nanswered_at: 2026-12-01T00:00:00-0800\n"),
            &f
        ));
        assert!(keep(&ask("status: pending\n"), &f));
        assert_eq!(cutoff("14d", clock::now()).map(|d| d.len()), Some(10));
        assert_eq!(
            cutoff("7", 864_000),
            Some(clock::local_day(864_000 - 7 * 86_400))
        );
        assert_eq!(cutoff("soon", 0), None);
        assert_eq!(cutoff("-3d", 0), None);
    }
}
