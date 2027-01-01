//! The lines under `fleet-bench chain`'s table that say which rows sit behind its numbers
//! native/chain_verbs.rs `notes` gathers each source, this lays
//! them out. A source that could not be read is `None`; each says what it
//! skips and what it prints in its place.

use fleet_base::json::{self, Value};

pub struct Notes<'a> {
    /// board_orphan_started's line, as its one reading words it (orphans.rs `Started::note`), "" for
    /// none; None when the board, the queue or the sightings cannot be read
    pub orphans: Option<&'a str>,
    /// merged_open_rows' line naming its rows (chain.rs merged_open_note), "" for none, None unread
    pub merged_open: Option<&'a str>,
    /// oldest_requested's `{project, id, since, h}`, and `via` for a split request
    pub oldest: Option<Value>,
    /// board_links' `{orphans, blocked}`
    pub links: Option<Value>,
    /// a line per unqueued plan with why its filing failed (plan_links.rs), passed through; "" for none
    pub plans_unqueued: &'a str,
    /// the line naming each landed_unverified epic with its check and ask (landed.rs), "" for none
    pub landed: &'a str,
    /// planlinks::loose's rows
    pub loose: Vec<Value>,
    pub prio: Option<Value>,
    /// The release link's `{overdue, drift}` (native/release.rs)
    pub release: Option<Value>,
    pub lead: Option<Value>,
    /// CHAIN_DAYS and BENCH_LEAD_DAYS, as written
    pub days: &'a str,
    pub lead_days: &'a str,
}

/// jq's `few`: the first 8, then how many more.
pub(super) fn few(xs: &[String]) -> String {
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
    merged_open(n.merged_open).into_iter().for_each(&mut put);
    if let Some(r) = n.oldest.as_ref().filter(|r| matches!(r, Value::Obj(_))) {
        let via = (r.at("via").as_str())
            .map(|v| format!(" via its open child {v}"))
            .unwrap_or_default();
        put(format!(
            "requested_unstarted_h: oldest is {}:{}{via}, open since {} ({}h)",
            field(r, "project"),
            field(r, "id"),
            field(r, "since"),
            field(r, "h")
        ));
    }
    if let Some(l) = &n.links {
        links(l, &mut put);
    }
    if !n.plans_unqueued.is_empty() {
        put(n.plans_unqueued.trim_end_matches('\n').to_string());
    }
    if !n.landed.is_empty() {
        put(n.landed.trim_end_matches('\n').to_string());
    }
    if !n.loose.is_empty() {
        put(loose(&n.loose));
    }
    if let Some(p) = n.prio.as_ref().and_then(prio) {
        put(p);
    }
    if let Some(r) = &n.release {
        release(r, &mut put);
    }
    put(lead(n));
    o
}

/// merged_open_rows' line under the table: none for no row, and a source that did not read said.
pub fn merged_open(note: Option<&str>) -> Option<String> {
    match note {
        None => Some(
            "merged_open_rows: the board or the queue unreadable, so its rows are not named".into(),
        ),
        Some("") => None,
        Some(line) => Some(line.to_string()),
    }
}

fn orphans(n: &Notes, put: &mut impl FnMut(String)) {
    match n.orphans.map(|t| t.trim_end_matches('\n')) {
        None => put(
            "board_orphan_started: the board, the queue or the sightings unreadable, so its rows are not named"
                .into(),
        ),
        Some("") => {}
        Some(line) => put(line.to_string()),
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
    let p50 = l.or("p50", &Value::Str("-".into())).text();
    format!(
        "request_to_live_h: p50 {p50}h over {} live in {}d ({} on merge, {} in a tag); of those merged in {}d, {} in no tag yet, {} unknown",
        json::num(l.at("hours").len()),
        n.days,
        field(l, "at_merge"),
        field(l, "in_release"),
        n.lead_days,
        field(l, "unreleased"),
        field(l, "unknown"),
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
            merged_open: Some(""),
            oldest: None,
            links: None,
            plans_unqueued: "",
            landed: "",
            loose: Vec::new(),
            prio: None,
            release: None,
            lead: None,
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
            "board_orphan_started: the board, the queue or the sightings unreadable, so its rows are not named\n\
             request_to_live_h: the done items or the release graph (hub releases --json) unreadable\n"
        );
        n.orphans = Some("");
        assert!(!lines(&n).contains("board_orphan_started"));
        assert!(!lines(&n).contains("merged_open_rows"));
        n.merged_open = Some("merged_open_rows: p:r1 (item s1)");
        assert!(lines(&n).contains("merged_open_rows: p:r1 (item s1)\n"));
        n.merged_open = None;
        assert!(lines(&n).contains("merged_open_rows: the board or the queue unreadable"));
    }

    #[test]
    fn the_orphan_line_passes_through_as_its_reading_words_it() {
        let mut n = base();
        n.orphans = Some("board_orphan_started: game:g-5, bnb:b-1\n");
        assert!(lines(&n).starts_with("board_orphan_started: game:g-5, bnb:b-1\n"));
    }

    #[test]
    fn link_lines_cap_at_eight_and_sort_the_blocked_by_when() {
        let mut n = base();
        let many: Vec<String> = (1..=10)
            .map(|i| format!(r#"{{"project":"p","id":"r{i}","why":"w"}}"#))
            .collect();
        n.links = j(&format!(
            r#"{{"orphans":[{}],"blocked":[{{"project":"p","id":"b2","rule":"r","at":"2026-12-02T10:00:00Z"}},{{"project":"p","id":"b1","rule":"r","at":"2026-12-01T10:00:00Z"}}]}}"#,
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
    }

    #[test]
    fn a_split_request_names_the_open_child_it_ages_by() {
        let mut n = base();
        n.oldest =
            j(r#"{"project":"binks","id":"ar-3014","since":"2026-12-05","h":600,"via":"bk-315"}"#);
        assert!(
            lines(&n).starts_with(
                "requested_unstarted_h: oldest is binks:ar-3014 via its open child bk-315, open since 2026-12-05 (600h)\n"
            ),
            "{}",
            lines(&n)
        );
    }

    #[test]
    fn the_rest_reads_as_the_jq_printed_it() {
        let mut n = base();
        n.oldest = j(r#"{"project":"game","id":"ga-3","since":"2026-12-01","h":50.5}"#);
        n.plans_unqueued = "plans_unqueued: one\n";
        n.loose = vec![j(r#"{"project":"p","row":"r-1","plan":"/a/b/plan.md"}"#).unwrap()];
        n.prio = j(r#"{"total":3,"origins":[{"origin":"human","n":2},{"origin":"dream","n":1}]}"#);
        n.release = j(
            r#"{"overdue":[{"project":"a/b","version":"v1","due_on":"2026-12-01","by":"tag"},{"project":"c","version":"v2","due_on":"2026-12-02","by":"cadence"}],"drift":[{"project":"a/b","sheet":"v3","tag":"v1.0.0"}]}"#,
        );
        n.lead = j(
            r#"{"hours":[1,2],"p50":null,"at_merge":1,"in_release":1,"unreleased":0,"unknown":2}"#,
        );
        assert_eq!(
            lines(&n),
            "requested_unstarted_h: oldest is game:ga-3, open since 2026-12-01 (50.5h)\n\
             plans_unqueued: one\n\
             plan_rows_loose: no phase takes p:r-1 (plan.md)\n\
             prio_default: 3 open rows with no priority or no #why that the last priority pass missed, by filer: human 2, dream 1\n\
             release_overdue: a/b v1 untagged, due since 2026-12-01, c v2 due since 2026-12-02\n\
             version_tag_drift: a/b sheet v3, tag v1.0.0\n\
             request_to_live_h: p50 -h over 2 live in 7d (1 on merge, 1 in a tag); of those merged in 30d, 0 in no tag yet, 2 unknown\n"
        );
    }

    #[test]
    fn a_zero_prio_total_prints_no_line() {
        let mut n = base();
        n.prio = j(r#"{"total":0,"origins":[]}"#);
        assert!(!lines(&n).contains("prio_default"));
    }
}
