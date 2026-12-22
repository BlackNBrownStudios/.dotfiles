//! Log's day and history sections: what a day shipped, from the records `day-log snapshot` writes
//! to `~/.agent/daylog/<date>.json` (day-log.timer, every 5 minutes). The sections are the ones
//! `day-log show` prints; the record's fields are read as written, nothing is recomputed.

use chrono::{DateTime, Local};
use hub_core::boards::DayRow;
use ratatui::text::{Line, Span};
use serde_json::Value;

use crate::fit::{clip_line, wrap, Cell, Table};
use crate::fmt::{dash, str_at, Palette};

/// Open PRs touched within this many days are listed; older ones are counted (`day-log show` does too).
pub const OPEN_DAYS: i64 = 7;

/// A bench session's plan by its heading (`plans::named`), as the web Log's bench says it.
fn plan_name(plan: &str) -> String {
    if plan.is_empty() {
        return String::new();
    }
    hub_core::plans::named(&hub_core::plans::path(plan))
}

fn local(ts: &str) -> Option<DateTime<Local>> {
    DateTime::parse_from_rfc3339(ts)
        .ok()
        .map(|t| t.with_timezone(&Local))
}

/// A timestamp as the local HH:MM, as day-log's `hm`.
fn hm(ts: &str) -> String {
    match local(ts) {
        Some(t) => t.format("%H:%M").to_string(),
        None => ts.get(11..16).unwrap_or("-").to_string(),
    }
}

/// Touched within OPEN_DAYS of `now`.
fn recent(pr: &Value, now: i64) -> bool {
    DateTime::parse_from_rfc3339(str_at(pr, "updated_at"))
        .is_ok_and(|t| t.timestamp() >= now - OPEN_DAYS * 86400)
}

/// The fleet line's session counts: the Sessions card's figures (`fleet.sessions`, written since
/// ar-4475), each "?" when it could not be read; a stored day from before has the bucket counts.
/// Chat and other (ar-7104) show only in a record that has them: a day stored before they existed
/// never read them, so it has no "?" for them either.
fn fleet_counts(f: &serde_json::Map<String, Value>) -> Vec<String> {
    if let Some(fig) = f.get("sessions").and_then(Value::as_object) {
        let shown = |(key, label): &(&str, &str)| match fig.get(*key) {
            Some(Value::Number(n)) => Some(format!("{label} {n}")),
            None if matches!(*key, "chat" | "other") => None,
            _ => Some(format!("{label} ?")),
        };
        return [
            ("working", "working"),
            ("need_you", "need you"),
            ("stalled", "stalled"),
            ("ready_to_close", "ready"),
            ("chat", "chat"),
            ("other", "other"),
        ]
        .iter()
        .filter_map(shown)
        .collect();
    }
    let mut b: Vec<(&String, i64)> = f
        .get("buckets")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .map(|(k, v)| (k, v.as_i64().unwrap_or(0)))
                .collect()
        })
        .unwrap_or_default();
    b.sort_by(|x, y| y.1.cmp(&x.1).then(x.0.cmp(y.0)));
    b.iter().map(|(k, v)| format!("{k} {v}")).collect()
}

/// The day's sessions: the `TOTAL` usage row, or the rows summed when there is none. What they
/// cost is on the Costs tab.
fn sessions(rec: &Value) -> Option<u64> {
    let u = rec["usage"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    match u.iter().find(|r| r["project"] == "TOTAL") {
        Some(t) => t["sessions"].as_u64(),
        None => Some(u.iter().filter_map(|r| r["sessions"].as_u64()).sum()),
    }
}

/// Log's day and where each section starts (for n/N).
pub struct Page {
    pub lines: Vec<Line<'static>>,
    pub sections: Vec<usize>,
}

/// The hour grid's project column: never wider than this, and never cut below the floor
/// to make room for hours (those clip at the right edge instead).
const GRID_NAME_MAX: usize = 24;
const GRID_NAME_MIN: usize = 8;

/// Merges per project per local hour (hub_core::boards::merges_by_hour), busiest project first
/// and the all-project `merged` row last; an hour with none reads `.`. Each line is clipped to `w`.
pub fn hour_grid(g: &hub_core::boards::HourGrid, p: Palette, w: usize) -> Vec<Line<'static>> {
    if g.hours.is_empty() {
        return vec![];
    }
    let name_w = g
        .rows
        .iter()
        .map(|r| r.project.chars().count())
        .chain(["merged".len()])
        .max()
        .unwrap_or(6)
        .min(GRID_NAME_MAX)
        .min(w.saturating_sub(3 * g.hours.len() + 5).max(GRID_NAME_MIN));
    let cells = |c: &[usize]| -> String {
        c.iter()
            .map(|n| match n {
                0 => "  .".to_string(),
                n => format!("{n:>3}"),
            })
            .collect()
    };
    let row = |name: &str, c: &[usize], total: usize| {
        let name: String = name.chars().take(name_w).collect();
        format!("{name:<name_w$}{}{total:>5}", cells(c))
    };
    let hours: String = g.hours.iter().map(|h| format!(" {h:02}")).collect();
    let mut out = vec![clip_line(
        Line::styled(format!("{:<name_w$}{hours}  all", "hour"), p.dim()),
        w,
    )];
    for r in &g.rows {
        out.push(clip_line(Line::raw(row(&r.project, &r.counts, r.total)), w));
    }
    out.push(clip_line(
        Line::styled(row("merged", &g.total, g.total.iter().sum()), p.head()),
        w,
    ));
    out
}

pub fn today(rec: Option<&Value>, p: Palette, now: i64, w: usize) -> Page {
    let Some(rec) = rec else {
        return Page {
            lines: vec![Line::styled(
                "No day record yet. The fleet-lease holder's day-log.timer writes one every 5 minutes: fleet-lease holder, then systemctl --user status day-log.timer there",
                p.warn(),
            )],
            sections: vec![],
        };
    };
    let mut out: Vec<Line<'static>> = vec![];
    let mut sections = vec![];
    out.push(today_head(rec, p, now, w));
    out.extend(
        wrap(&today_summary(rec, now), "  ", w)
            .into_iter()
            .map(|l| clip_line(Line::raw(l), w)),
    );

    out.extend(waiting_line(rec, p, w));

    // SESSIONS: the bench for the day
    if let Some(b) = rec["bench"].as_object() {
        let ss = b
            .get("sessions")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        day_section(
            &mut out,
            &mut sections,
            format!("SESSIONS ({})", ss.len()),
            p,
        );
        out.extend(bench_body(b, ss, p, w));
    }

    let grid = hub_core::boards::merges_by_hour(rec, &Local);
    out.extend(hour_grid(&grid, p, w));

    // TIMELINE, newest first, the date dropped
    let tl = timeline(rec);
    day_section(
        &mut out,
        &mut sections,
        format!("TIMELINE ({})", tl.len()),
        p,
    );
    out.extend(
        tl.iter()
            .rev()
            .map(|l| clip_line(Line::raw(format!("  {}", l.get(11..).unwrap_or(l))), w)),
    );
    Page {
        lines: out,
        sections,
    }
}

/// What waits on you is Home's to list and answer; the day says how much, under the headline.
fn waiting_line(rec: &Value, p: Palette, w: usize) -> Option<Line<'static>> {
    let n = hub_core::boards::waiting_total(rec);
    (n > 0).then(|| {
        clip_line(
            Line::from(vec![
                Span::styled(format!("{n} waiting on you"), p.warn()),
                Span::styled(
                    format!("  {} answers them", hub_core::layout::bar_label("home")),
                    p.dim(),
                ),
            ]),
            w,
        )
    })
}

/// The day's timeline entries, oldest first; the caller reverses them and drops the date.
fn timeline(rec: &Value) -> Vec<&str> {
    rec["timeline"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default()
}

/// A blank line, then a section's title, noting where the title sits in `sections`.
fn day_section(out: &mut Vec<Line<'static>>, sections: &mut Vec<usize>, title: String, p: Palette) {
    out.push(Line::raw(""));
    sections.push(out.len());
    out.push(Line::styled(title, p.head()));
}

/// The day's headline: its date, whether it is live and when it was gathered, what was unreadable.
fn today_head(rec: &Value, p: Palette, now: i64, w: usize) -> Line<'static> {
    let date = str_at(rec, "date");
    let day = chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .map_or(date.to_string(), |d| d.format("%a %Y-%m-%d").to_string());
    let live = rec["live"].as_bool().unwrap_or(false);
    let gathered = str_at(rec, "gathered_at");
    let mut head = vec![Span::styled(format!("DAY  {day}  "), p.head())];
    head.push(if live {
        let old = local(gathered).map_or(0, |t| now - t.timestamp());
        Span::styled(
            format!("live, gathered {}", hm(gathered)),
            if old > 900 { p.warn() } else { p.dim() },
        )
    } else {
        Span::styled(
            format!(
                "past day, last gathered {}",
                gathered.get(..16).unwrap_or(gathered).replace('T', " ")
            ),
            p.dim(),
        )
    });
    if let Some(u) = rec["unreadable"].as_array().filter(|u| !u.is_empty()) {
        let names: Vec<&str> = u.iter().filter_map(Value::as_str).collect();
        head.push(Span::styled(
            format!("  {}: {}", hub_core::reading::NOT_READ, names.join(", ")),
            p.warn(),
        ));
    }
    clip_line(Line::from(head), w)
}

/// The figures under the headline, one item each: merged, open, sessions, spend, the fleet and its holds.
fn today_summary(rec: &Value, now: i64) -> Vec<String> {
    let n = hub_core::boards::day_counts(rec);
    let open = rec["open"].as_array();
    // The words Log's tiles say (`vocab::TILES`), inline in lower case.
    let word = |k| hub_core::vocab::tile(k).to_lowercase();
    let mut items = vec![format!(
        "{} {} in {} repos",
        word("merged"),
        n.merged,
        n.repos
    )];
    if let Some(o) = open {
        let fresh = o.iter().filter(|x| recent(x, now)).count();
        items.push(format!(
            "{} {fresh} (+{} older)",
            word("open"),
            o.len() - fresh
        ));
    }
    items.push(format!(
        "{} sessions",
        sessions(rec).map_or("-".into(), |n| n.to_string())
    ));
    items.push(hub_core::costs::spend_badge());
    if let Some(f) = rec["fleet"].as_object() {
        let mut fl = fleet_counts(f);
        fl.push(format!(
            "unity runs {}",
            f.get("unity_runs").and_then(Value::as_i64).unwrap_or(0)
        ));
        items.push(format!("fleet {}", fl.join(" ")));
        for h in f
            .get("holds")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            items.push(format!(
                "HOLD {} since {} by {}",
                str_at(h, "resource"),
                hm(str_at(h, "since")),
                str_at(h, "by")
            ));
        }
    }
    items
}

/// The bench under its SESSIONS title: the headline wrapped, then one row per session `ss`.
fn bench_body(
    b: &serde_json::Map<String, Value>,
    ss: &[Value],
    p: Palette,
    w: usize,
) -> Vec<Line<'static>> {
    let words: Vec<&str> = b
        .get("headline")
        .and_then(Value::as_str)
        .unwrap_or("")
        .split_whitespace()
        .collect();
    let mut out: Vec<Line<'static>> = wrap(&words, " ", w.saturating_sub(2))
        .into_iter()
        .map(|l| Line::styled(format!("  {l}"), p.dim()))
        .collect();
    let num = |v: &Value| match v {
        Value::Null => "-".to_string(),
        v => v.to_string(),
    };
    out.extend(
        Table {
            header: vec![
                "SESSION", "PLAN", "PHASE", "WORK h", "WAIT h", "PRS", "REDS",
            ],
            rows: ss
                .iter()
                .map(|x| {
                    let t = str_at(x, "target");
                    let t = t.split_once('/').map_or(t, |(_, r)| r);
                    vec![
                        t.strip_suffix(":1").unwrap_or(t).to_string().into(),
                        dash(plan_name(str_at(x, "plan"))).into(),
                        dash(str_at(x, "phase")).into(),
                        num(&x["working_h"]).into(),
                        num(&x["waiting_h"]).into(),
                        num(&x["prs_merged"]).into(),
                        num(&x["ci_reds"]).into(),
                    ]
                })
                .collect(),
            keep: vec![0, 2, 3, 4, 5, 6, 1],
            right: vec![3, 4, 5, 6],
            cap: vec![(0, 32), (1, 28)],
            ..Default::default()
        }
        .fit(w, p.head()),
    );
    out
}

/// Log's history list: one row per recorded day, newest first, `sel` highlighted.
pub fn history(days: &[DayRow], sel: usize, p: Palette, w: usize) -> Vec<Line<'static>> {
    if days.is_empty() {
        return vec![Line::styled(
            "No day records yet. The fleet-lease holder's day-log.timer writes one every 5 minutes.",
            p.warn(),
        )];
    }
    let max = days.iter().map(|d| d.merged).max().unwrap_or(0).max(1);
    let rows = days
        .iter()
        .rev()
        .map(|d| {
            let day = chrono::NaiveDate::parse_from_str(&d.date, "%Y-%m-%d")
                .map_or(d.date.clone(), |x| x.format("%a %m-%d").to_string());
            let mut areas: Vec<(&String, &usize)> = d.areas.iter().collect();
            areas.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
            let areas: Vec<String> = areas.iter().map(|(a, n)| format!("{a} {n}")).collect();
            vec![
                Cell::from(format!("{day}{}", if d.live { " live" } else { "" })),
                d.merged.to_string().into(),
                "#".repeat((d.merged * 20).div_ceil(max)).into(),
                d.repos.to_string().into(),
                d.sessions.map_or("-".into(), |n| n.to_string()).into(),
                d.ci.as_ref()
                    .map_or("-".into(), |c| format!("{:.1}", c.pool_h))
                    .into(),
                areas.join(", ").into(),
            ]
        })
        .collect();
    let mut lines = Table {
        header: vec!["DAY", "MERGED", "", "REPOS", "SESSIONS", "CI H", "AREAS"],
        rows,
        keep: vec![0, 1, 5, 4, 3, 2],
        flex: Some(6),
        flexmin: 16,
        right: vec![1, 3, 4, 5],
        ..Default::default()
    }
    .fit(w, p.head());
    if let Some(l) = lines.get_mut(sel + 1) {
        l.style = p.sel();
    }
    lines
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::fit::plain;
    use hub_core::boards::day_row;

    pub fn record() -> Value {
        serde_json::json!({
            "schema": 1, "date": "2026-11-03", "live": true,
            "gathered_at": "2026-11-03T12:26:03-08:00", "unreadable": [],
            "merged": [
                {"repo": ".dotfiles", "number": 722, "title": "feat(hub-tui): hub infra board",
                 "merged_at": "2026-11-03T18:07:38Z", "area": "Agent runtime", "group": "hub", "by": "hub-jobs"},
                {"repo": "unity-core-playground", "number": 1593, "title": "test(kit): WaitUntil fails",
                 "merged_at": "2026-11-03T17:04:06Z", "area": "Games", "group": "kit", "by": null}
            ],
            "open": [
                {"repo": "unity-core-playground", "number": 1649, "title": "feat(store): Steam kits",
                 "created_at": "2026-11-03T18:18:56Z", "updated_at": "2026-11-03T20:24:20Z",
                 "draft": false, "ci": "PENDING", "by": "agent-41"},
                {"repo": "x", "number": 1, "title": "old", "created_at": "2026-09-01T00:00:00Z",
                 "updated_at": "2026-09-01T00:00:00Z", "draft": false, "ci": null, "by": null}
            ],
            "waiting": {
                "main": [{"repo": "unity-core-playground", "reason": "unity-core-playground red: Shots"}],
                "needs": [{"who": "dotfiles", "reason": "1 pending ask(s)", "idle_min": 2}],
                "asks": [{"id": "ggK2ey", "project": "dotfiles", "kind": "question",
                          "question": "rename the\\nbucket?", "created": "2026-11-03T12:17:46-0800"}]
            },
            "fleet": {"sessions": {"headline": 35, "working": 27, "need_you": 8, "stalled": 0, "ready_to_close": "?", "chat": 2}, "holds": [], "unity_runs": 3},
            "bench": {"headline": "bench 24h: 108 sessions, 218 phases ticked",
                      "sessions": [{"target": "hub/dotfiles:1", "plan": "hub-plan", "phase": "6/6",
                                    "working_h": 18.3, "waiting_h": 0.6, "prs_merged": 7,
                                    "ci_reds": 0, "cost_usd": 211.22}]},
            "usage": [{"project": "dotfiles", "sessions": 15, "tokens": 865_949_077u64, "cost_usd": 418.63},
                      {"project": "TOTAL", "sessions": 65, "tokens": 2_661_687_794u64, "cost_usd": 1282.41}],
            "timeline": ["2026-11-03 11:50  hub/dotfiles:1  new: NEEDS (1 pending ask(s))",
                         "2026-11-03 12:06  lab/agent-10:1  stage NEEDS -> WORKING"]
        })
    }

    use crate::fit::plain_text as text;

    // 2026-11-03 20:30Z
    const NOW: i64 = 1_793_737_800;

    #[test]
    fn the_hour_grid_has_a_row_per_project_busiest_first_and_the_total_last() {
        let rec = serde_json::json!({"merged": [
            {"repo": ".dotfiles", "project": "dotfiles", "merged_at": "2026-11-03T16:07:38Z"},
            {"repo": ".dotfiles", "project": "dotfiles", "merged_at": "2026-11-03T18:07:38Z"},
            {"repo": "unity-core-playground", "project": "a-very-long-project-name-indeed", "merged_at": "2026-11-03T18:04:06Z"}
        ]});
        let g = hub_core::boards::merges_by_hour(
            &rec,
            &chrono::FixedOffset::west_opt(8 * 3600).unwrap(),
        );
        let t = text(&hour_grid(&g, Palette { no_color: true }, 160));
        assert_eq!(
            t,
            [
                "hour                     08 09 10  all",
                "dotfiles                  1  .  1    2",
                "a-very-long-project-name  .  .  1    1",
                "merged                    1  .  2    3",
            ]
            .join("\n")
        );
        // A narrow pane gives the hours the room and cuts the name instead.
        let t = text(&hour_grid(&g, Palette { no_color: true }, 30));
        assert!(t.starts_with("hour             08 09 10  all"), "{t}");
        assert!(t.contains("\na-very-long-proj  .  .  1    1\n"), "{t}");
        // A whole day of hours still fits 80 columns: clipped, never wrapped or overflowing.
        let mut all: Vec<_> = (0..24).map(|h| serde_json::json!({"repo": "r", "merged_at": format!("2026-11-03T{h:02}:00:00Z")})).collect();
        all.push(serde_json::json!({"repo": "s", "merged_at": "2026-11-03T05:00:00Z"}));
        let g = hub_core::boards::merges_by_hour(&serde_json::json!({"merged": all}), &chrono::Utc);
        let lines = hour_grid(&g, Palette { no_color: true }, 80);
        assert_eq!(lines.len(), 4);
        assert!(lines.iter().all(|l| plain(l).chars().count() <= 80));
        assert!(hour_grid(&Default::default(), Palette { no_color: true }, 80).is_empty());
    }

    #[test]
    fn every_section_is_there_in_the_bash_boards_order() {
        let pg = today(Some(&record()), Palette { no_color: true }, NOW, 160);
        let t = text(&pg.lines);
        let at = |s: &str| t.find(s).unwrap_or_else(|| panic!("no {s} in\n{t}"));
        assert!(at("3 waiting on you  2 Home answers them") < at("SESSIONS (1)"));
        assert!(!t.contains("WAITING ON YOU"), "Home lists them");
        assert!(
            !t.contains("MERGED (2)") && !t.contains("STILL OPEN"),
            "the Work table has them"
        );
        assert!(at("SESSIONS (1)") < at("TIMELINE (2)"));
        let rows: Vec<String> = pg.lines.iter().map(plain).collect();
        let line = |from: usize, f: &dyn Fn(&str) -> bool| {
            from + rows[from..].iter().position(|l| f(l)).unwrap()
        };
        let sessions = line(0, &|l| l.starts_with("SESSIONS (1)"));
        let grid = line(sessions, &|l| l.starts_with("unity-core"));
        let timeline = line(sessions, &|l| l.starts_with("TIMELINE (2)"));
        assert!(
            grid < timeline,
            "merges by hour sit under the sessions table, before the timeline\n{t}"
        );
        assert_eq!(pg.sections.len(), 2);
        for i in &pg.sections {
            assert!(plain(&pg.lines[*i])
                .chars()
                .next()
                .unwrap()
                .is_ascii_uppercase());
        }
        assert!(
            t.contains("merged 2 in 2 repos  open 1 (+1 older)  65 sessions  spend: 8 Costs"),
            "{t}"
        );
        assert!(
            t.contains("fleet working 27 need you 8 stalled 0 ready ? chat 2 unity runs 3"),
            "{t}"
        );
        assert!(
            !t.contains("$211") && !t.contains("COST"),
            "a session's cost is its row on Costs Spend, not a column here: {t}"
        );
        // Newest timeline line first.
        assert!(at("stage NEEDS -> WORKING") < at("new: NEEDS"));
    }

    #[test]
    fn a_past_day_says_it_is_past() {
        let mut r = record();
        r["live"] = false.into();
        r["open"] = Value::Null;
        let t = text(&today(Some(&r), Palette { no_color: true }, NOW, 120).lines);
        assert!(
            t.contains("past day, last gathered 2026-11-03 12:26"),
            "{t}"
        );
    }

    #[test]
    fn no_record_says_who_writes_it() {
        let t = text(&today(None, Palette { no_color: true }, NOW, 120).lines);
        assert!(t.contains("day-log.timer"));
    }

    #[test]
    fn narrow_panes_never_overflow() {
        for w in [30, 60, 90] {
            for l in today(Some(&record()), Palette { no_color: true }, NOW, w).lines {
                assert!(
                    unicode_width::UnicodeWidthStr::width(plain(&l).as_str()) <= w,
                    "{w}: {}",
                    plain(&l)
                );
            }
        }
    }

    #[test]
    fn history_is_newest_first_with_the_selection_marked() {
        let mut old = record();
        old["date"] = "2026-11-02".into();
        old["live"] = false.into();
        old["merged"] = serde_json::json!([]);
        old["ci"] = serde_json::json!({"repos": {"a": {"cost": {"runs": 204, "hours": {"pool": 186.6, "gate": 161.02}}}}});
        let rows = vec![
            day_row("2026-11-02", &old),
            day_row("2026-11-03", &record()),
        ];
        let l = history(&rows, 1, Palette { no_color: false }, 120);
        let t = text(&l);
        assert!(t.contains("CI H"), "{t}");
        assert!(
            t.lines()
                .any(|r| r.contains("Mon 11-02") && r.contains("186.6")),
            "{t}"
        );
        assert!(
            t.find("Tue 11-03 live").unwrap() < t.find("Mon 11-02").unwrap(),
            "{t}"
        );
        assert!(t.contains("Agent runtime 1, Games 1"), "{t}");
        assert_eq!(l[2].style, Palette::default().sel());
    }
}
