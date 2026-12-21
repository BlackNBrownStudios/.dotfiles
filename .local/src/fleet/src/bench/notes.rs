//! The lines under `fleet-bench chain`'s table that say which rows sit behind its numbers
//! (`store chain-notes`): chain.sh's chain_notes gathers each source into a file, this lays them
//! out as the jq it replaced did. A source that could not be read is `None`; each says what it
//! skips and what it prints in its place.

use crate::json::{self, Value};
use std::cmp::Ordering;

pub struct Notes<'a> {
    /// board_orphan_started's rows, one a line; None when the board or the queue cannot be read
    pub orphans: Option<&'a str>,
    /// the store sync probe's red line, when it ran and said one
    pub behind: &'a str,
    /// oldest_requested's `{project, id, since, h}`
    pub oldest: Option<Value>,
    /// board_links' `{orphans, blocked, urgent, urgent_boards}`
    pub links: Option<Value>,
    /// the line naming the old plans that wait on the human, passed through; "" for none
    pub plans_old: &'a str,
    /// planlinks::loose's rows
    pub loose: Option<Vec<Value>>,
    pub prio: Option<Value>,
    /// release_kpis' `{overdue, drift}`
    pub release: Option<Value>,
    /// lead_untrusted's KPIs, joined as `a, b`
    pub held: &'a str,
    pub lead: Option<Value>,
    pub stats: Option<Value>,
    pub ingest: &'a str,
    /// CHAIN_DAYS and BENCH_LEAD_DAYS, as written
    pub days: &'a str,
    pub lead_days: &'a str,
}

/// jq's `few`: the first 8, then how many more.
fn few(xs: &[String]) -> String {
    let more = if xs.len() > 8 {
        format!(", {} more", xs.len() - 8)
    } else {
        String::new()
    };
    format!("{}{more}", xs[..xs.len().min(8)].join(", "))
}

/// `.key // []`, as the array it is (a non-array holds no rows).
fn list<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.or(key, &Value::Null).items()
}

fn field(v: &Value, key: &str) -> String {
    v.at(key).text()
}

pub fn lines(n: &Notes) -> String {
    let mut o = String::new();
    let mut put = |s: String| {
        o.push_str(&s);
        o.push('\n');
    };
    orphans(n, &mut put);
    if let Some(r) = n.oldest.as_ref().filter(|r| matches!(r, Value::Obj(_))) {
        put(format!(
            "requested_unstarted_h: oldest is {}:{}, open since {} ({}h)",
            field(r, "project"),
            field(r, "id"),
            field(r, "since"),
            field(r, "h")
        ));
    }
    if let Some(l) = &n.links {
        links(l, &mut put);
    }
    if !n.plans_old.is_empty() {
        put(n.plans_old.trim_end_matches('\n').to_string());
    }
    if let Some(l) = n.loose.as_ref().filter(|l| !l.is_empty()) {
        put(loose(l));
    }
    if let Some(p) = n.prio.as_ref().and_then(prio) {
        put(p);
    }
    if let Some(r) = &n.release {
        release(r, &mut put);
    }
    put(lead(n));
    put(stats(n));
    o
}

fn orphans(n: &Notes, put: &mut impl FnMut(String)) {
    match n.orphans.map(|t| t.trim_end_matches('\n')) {
        None => put(
            "board_orphan_started: the board or the queue unreadable, so its rows are not named"
                .into(),
        ),
        Some("") => {}
        Some(_) if !n.behind.is_empty() => put(format!(
            "board_orphan_started: not counted while a store sync is behind (store-sync-fresh): {}",
            n.behind
        )),
        Some(rows) => put(format!(
            "board_orphan_started: {}",
            rows.split('\n')
                .collect::<Vec<_>>()
                .join(",")
                .replace(',', ", ")
        )),
    }
}

fn loose(l: &[Value]) -> String {
    let rows: Vec<String> = l
        .iter()
        .map(|r| {
            let plan = field(r, "plan");
            let name = plan.rsplit('/').next().unwrap_or("");
            format!("{}:{} ({name})", field(r, "project"), field(r, "row"))
        })
        .collect();
    format!("plan_rows_loose: no phase takes {}", few(&rows))
}

/// The prio_default line, none while no open row ranks by default.
fn prio(p: &Value) -> Option<String> {
    p.at("total").as_f64().filter(|t| *t > 0.0)?;
    let by: Vec<String> = list(p, "origins")
        .iter()
        .take(8)
        .map(|o| format!("{} {}", field(o, "origin"), field(o, "n")))
        .collect();
    Some(format!(
        "prio_default: {} open rows with no priority or no #why that the last priority pass missed, by filer: {}",
        field(p, "total"),
        by.join(", ")
    ))
}

fn links(l: &Value, put: &mut impl FnMut(String)) {
    let rows = |key: &str, f: &dyn Fn(&Value) -> String| -> Option<String> {
        let xs: Vec<String> = list(l, key).iter().map(f).collect();
        (!xs.is_empty()).then(|| few(&xs))
    };
    if let Some(s) = rows("orphans", &|r| {
        format!(
            "{}:{} ({})",
            field(r, "project"),
            field(r, "id"),
            field(r, "why")
        )
    }) {
        put(format!("orphan_request_rows: {s}"));
    }
    let mut blocked: Vec<&Value> = list(l, "blocked").iter().collect();
    blocked.sort_by(|a, b| json::cmp(a.at("at"), b.at("at")));
    let xs: Vec<String> = blocked
        .iter()
        .map(|r| {
            let at = match r.at("at") {
                Value::Str(s) => json::head(s, 10).to_string(),
                v => v.text(),
            };
            format!(
                "{}:{} ({} {})",
                field(r, "project"),
                field(r, "id"),
                field(r, "rule"),
                at
            )
        })
        .collect();
    if !xs.is_empty() {
        put(format!(
            "next_up_blocked: skipped for a split over 24h ago, oldest first: {}",
            few(&xs)
        ));
    }
    let u = l.or("urgent", &Value::Null);
    if u.truthy() {
        put(format!(
            "stale_urgent_d: oldest is {}:{}, filed {} ({}d)",
            field(u, "project"),
            field(u, "id"),
            field(u, "since"),
            field(u, "days")
        ));
    }
    if let Some(s) = rows("urgent_boards", &|r| {
        format!("{} {}", field(r, "project"), field(r, "n"))
    }) {
        put(format!("urgent_per_board: {s}"));
    }
}

fn release(r: &Value, put: &mut impl FnMut(String)) {
    let over: Vec<String> = list(r, "overdue")
        .iter()
        .map(|o| {
            let how = match o.at("by").as_str() {
                Some("target") => "targeted for",
                Some("tag") => "untagged, due since",
                _ => "due since",
            };
            format!(
                "{} {} {how} {}",
                field(o, "project"),
                field(o, "version"),
                field(o, "due_on")
            )
        })
        .collect();
    if !over.is_empty() {
        put(format!("release_overdue: {}", over.join(", ")));
    }
    let drift: Vec<String> = list(r, "drift")
        .iter()
        .map(|d| {
            format!(
                "{} sheet {}, tag {}",
                field(d, "project"),
                field(d, "sheet"),
                field(d, "tag")
            )
        })
        .collect();
    if !drift.is_empty() {
        put(format!("version_tag_drift: {}", drift.join(", ")));
    }
}

fn lead(n: &Notes) -> String {
    let Some(l) = &n.lead else {
        return "request_to_live_h: the done items or the release graph (hub releases --json) unreadable".into();
    };
    let held = if n.held.is_empty() {
        String::new()
    } else {
        format!("; reads ? until {}", n.held)
    };
    let p50 = l.or("p50", &Value::Str("-".into())).text();
    format!(
        "request_to_live_h: p50 {p50}h over {} live in {}d ({} on merge, {} in a tag); of those merged in {}d, {} in no tag yet, {} unknown{held}",
        json::num(l.at("hours").len()),
        n.days,
        field(l, "at_merge"),
        field(l, "in_release"),
        n.lead_days,
        field(l, "unreleased"),
        field(l, "unknown"),
    )
}

fn stats(n: &Notes) -> String {
    let Some(s) = &n.stats else {
        return format!("wants_unstamped: {} unreadable", n.ingest);
    };
    let by = match s.at("by_project") {
        Value::Obj(kv) if s.at("total").as_f64() != Some(0.0) => {
            let mut es: Vec<&(String, Value)> = kv.iter().collect();
            es.sort_by(|a, b| {
                let neg = |e: &(String, Value)| -e.1.at("unstamped").as_f64().unwrap_or(0.0);
                neg(a).partial_cmp(&neg(b)).unwrap_or(Ordering::Equal)
            });
            let xs: Vec<String> = es
                .iter()
                .map(|(k, v)| format!("{k} {}/{}", field(v, "unstamped"), field(v, "total")))
                .collect();
            format!(" ({})", xs.join(", "))
        }
        _ => String::new(),
    };
    format!(
        "wants_unstamped: {} of {} human-channel agent rows added in {}d carry no #requested, by project{by}",
        field(s, "unstamped"),
        field(s, "total"),
        n.days
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn j(s: &str) -> Option<Value> {
        json::parse(s)
    }

    fn base<'a>() -> Notes<'a> {
        Notes {
            orphans: Some(""),
            behind: "",
            oldest: None,
            links: None,
            plans_old: "",
            loose: None,
            prio: None,
            release: None,
            held: "",
            lead: None,
            stats: None,
            ingest: "/x/ingest.jsonl",
            days: "7",
            lead_days: "30",
        }
    }

    #[test]
    fn unread_sources_say_so_and_empty_ones_say_nothing() {
        let mut n = base();
        n.orphans = None;
        assert_eq!(
            lines(&n),
            "board_orphan_started: the board or the queue unreadable, so its rows are not named\n\
             request_to_live_h: the done items or the release graph (hub releases --json) unreadable\n\
             wants_unstamped: /x/ingest.jsonl unreadable\n"
        );
        n.orphans = Some("");
        assert!(!lines(&n).contains("board_orphan_started"));
    }

    #[test]
    fn orphan_rows_join_or_give_way_to_a_store_sync_that_is_behind() {
        let mut n = base();
        n.orphans = Some("game:g-5\nbnb:b-1\n");
        assert!(lines(&n).starts_with("board_orphan_started: game:g-5, bnb:b-1\n"));
        n.behind = "notes store sync stuck: a merge conflict";
        assert!(lines(&n).starts_with(
            "board_orphan_started: not counted while a store sync is behind (store-sync-fresh): notes store sync stuck: a merge conflict\n"
        ));
    }

    #[test]
    fn link_lines_cap_at_eight_and_sort_the_blocked_by_when() {
        let mut n = base();
        let many: Vec<String> = (1..=10)
            .map(|i| format!(r#"{{"project":"p","id":"r{i}","why":"w"}}"#))
            .collect();
        n.links = j(&format!(
            r#"{{"orphans":[{}],"blocked":[{{"project":"p","id":"b2","rule":"r","at":"2026-12-02T10:00:00Z"}},{{"project":"p","id":"b1","rule":"r","at":"2026-12-01T10:00:00Z"}}],"urgent":{{"project":"u","id":"u-1","since":"2026-11-01","days":9}},"urgent_boards":[{{"project":"u","n":6}}]}}"#,
            many.join(",")
        ));
        let out = lines(&n);
        assert!(
            out.contains("orphan_request_rows: p:r1 (w), p:r2 (w)"),
            "{out}"
        );
        assert!(out.contains("p:r8 (w), 2 more\n"), "{out}");
        assert!(
            out.contains("oldest first: p:b1 (r 2026-12-01), p:b2 (r 2026-12-02)\n"),
            "{out}"
        );
        assert!(
            out.contains("stale_urgent_d: oldest is u:u-1, filed 2026-11-01 (9d)\n"),
            "{out}"
        );
        assert!(out.contains("urgent_per_board: u 6\n"), "{out}");
    }

    #[test]
    fn the_rest_reads_as_the_jq_printed_it() {
        let mut n = base();
        n.oldest = j(r#"{"project":"game","id":"ga-3","since":"2026-12-01","h":50.5}"#);
        n.plans_old = "plans_old: one\n";
        n.loose = Some(vec![j(
            r#"{"project":"p","row":"r-1","plan":"/a/b/plan.md"}"#,
        )
        .unwrap()]);
        n.prio = j(r#"{"total":3,"origins":[{"origin":"human","n":2},{"origin":"dream","n":1}]}"#);
        n.release = j(
            r#"{"overdue":[{"project":"a/b","version":"v1","due_on":"2026-12-01","by":"tag"},{"project":"c","version":"v2","due_on":"2026-12-02","by":"cadence"}],"drift":[{"project":"a/b","sheet":"v3","tag":"v1.0.0"}]}"#,
        );
        n.held = "ledger_coverage 0.5 (min 0.95)";
        n.lead = j(
            r#"{"hours":[1,2],"p50":null,"at_merge":1,"in_release":1,"unreleased":0,"unknown":2}"#,
        );
        n.stats = j(
            r#"{"total":5,"unstamped":3,"by_project":{"a":{"total":3,"unstamped":1},"b":{"total":2,"unstamped":2}}}"#,
        );
        assert_eq!(
            lines(&n),
            "requested_unstarted_h: oldest is game:ga-3, open since 2026-12-01 (50.5h)\n\
             plans_old: one\n\
             plan_rows_loose: no phase takes p:r-1 (plan.md)\n\
             prio_default: 3 open rows with no priority or no #why that the last priority pass missed, by filer: human 2, dream 1\n\
             release_overdue: a/b v1 untagged, due since 2026-12-01, c v2 due since 2026-12-02\n\
             version_tag_drift: a/b sheet v3, tag v1.0.0\n\
             request_to_live_h: p50 -h over 2 live in 7d (1 on merge, 1 in a tag); of those merged in 30d, 0 in no tag yet, 2 unknown; reads ? until ledger_coverage 0.5 (min 0.95)\n\
             wants_unstamped: 3 of 5 human-channel agent rows added in 7d carry no #requested, by project (b 2/2, a 1/3)\n"
        );
    }

    #[test]
    fn an_empty_window_lists_no_projects_and_a_zero_prio_total_no_line() {
        let mut n = base();
        n.stats = j(r#"{"total":0,"unstamped":0,"by_project":{}}"#);
        n.prio = j(r#"{"total":0,"origins":[]}"#);
        let out = lines(&n);
        assert!(out.ends_with("wants_unstamped: 0 of 0 human-channel agent rows added in 7d carry no #requested, by project\n"));
        assert!(!out.contains("prio_default"));
    }
}
