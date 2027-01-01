//! Log's Day: what a day shipped, from the record `day-log snapshot` writes to
//! `~/.agent/daylog/<date>.json` (day-log.timer, every 5 minutes), and the days before it: charts
//! on the web (`history`), a table of numbers in the terminal (`days_table`). Described once:
//! hub-tui `pagedraw.rs` and agent-web `page.js` draw it. Every figure is
//! the record's as written, or `boards`' count of it.

use agent_core::forge::OPEN_DAYS;
use chrono::{Local, NaiveDate, TimeZone};
use serde_json::Value;

use crate::boards::{self, DayRow, HourGrid};
use crate::display::Shown;
use crate::links::{Kind, Link};
use crate::log_bench;
use crate::view::{
    clock, Bar, Cell, Chart, Col, Fold, Head, Part, Row, Run, Section, Seg, Swatch, Table, Tile,
    Tone, Unit, OTHER, SLOTS,
};

/// The history charts show this many days.
pub const CHART_DAYS: usize = 30; // mechanism: a month of days, as the Costs charts show
/// A live record gathered longer ago than this is late: day-log.timer writes every 5 minutes.
const LATE_SECS: i64 = 900; // mechanism: three missed passes of the 5-minute timer
const NO_RECORD: &str = "No day record yet. The fleet-lease holder's day-log.timer writes one every 5 minutes: fleet-lease holder, then systemctl --user status day-log.timer there";

/// Day's sections: the day's head and figures, its sessions, its merges by hour and its timeline.
/// With no record, the line that says who writes one.
pub fn day(rec: Option<&Value>, grid: &HourGrid, now: i64) -> Vec<Section> {
    let Some(rec) = rec else {
        return vec![Section {
            id: "day",
            head: Some(Head::new("Day", Tone::Warn, None)),
            parts: vec![Part::Tiles {
                tiles: vec![
                    Tile::figure("Day record", crate::reading::NO_DATA, Tone::Warn)
                        .noted(NO_RECORD),
                ],
            }],
        }];
    };
    let mut out = vec![Section {
        id: "day",
        head: Some(day_head(rec, now)),
        parts: figures(rec, now),
    }];
    let ss = log_bench::sessions(rec);
    if !ss.is_empty() {
        out.push(log_bench::section(&ss.iter().collect::<Vec<_>>(), None));
    }
    out.extend(by_hour(grid).map(|c| Section {
        id: "hours",
        head: None,
        parts: vec![Part::Chart(c)],
    }));
    out.extend(timeline(rec));
    out
}

/// The day's date, whether it is live and when it was gathered, and what could not be read.
fn day_head(rec: &Value, now: i64) -> Head {
    let date = rec["date"].as_str().unwrap_or("");
    let gathered = rec["gathered_at"].as_str().unwrap_or("");
    let at = crate::fleet::ts(gathered);
    let live = rec["live"].as_bool().unwrap_or(false);
    let mut says = if live {
        format!(
            "{}  live, gathered {}",
            weekday(date),
            at.map_or("?".into(), |t| clock(t, now))
        )
    } else {
        let last = gathered.get(..16).unwrap_or(gathered).replace('T', " ");
        format!("{}  past day, last gathered {last}", weekday(date))
    };
    let unread: Vec<&str> = rec["unreadable"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if !unread.is_empty() {
        says += &format!("  {}: {}", crate::reading::NOT_READ, unread.join(", "));
    }
    let late = live && at.is_some_and(|t| now - t > LATE_SECS);
    Head::new(
        "Day",
        Tone::warn_if(late || !unread.is_empty(), Tone::Plain),
        Some(&says),
    )
}

/// A date with its weekday, `Tue 2026-11-03`; a date that does not parse as it is.
fn weekday(date: &str) -> String {
    NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .map_or(date.to_string(), |d| d.format("%a %Y-%m-%d").to_string())
}

/// The tiles, the bench's headline, then the fleet's counts and its holds as tiles.
fn figures(rec: &Value, now: i64) -> Vec<Part> {
    let mut out = vec![tiles(rec, now)];
    // The bench's headline is a sentence, so it reads at body size, never as a caption.
    out.extend(Part::lines(
        [rec["bench"]["headline"].as_str().unwrap_or("")],
        Tone::Plain,
    ));
    if let Some(f) = rec["fleet"].as_object() {
        out.push(fleet_tiles(f, now));
    }
    out.push(Part::Keys {
        keys: "[ ] day   t today",
    });
    out
}

/// Whether the record is of the day `now` falls on, in the host's time as `day-log` dates it.
fn is_today(rec: &Value, now: i64) -> bool {
    let today = Local.timestamp_opt(now, 0).single();
    today.is_some_and(|t| rec["date"].as_str() == Some(&t.format("%Y-%m-%d").to_string()))
}

/// How many of the open PRs were last touched over `OPEN_DAYS` before the record was gathered.
fn older(rec: &Value, now: i64) -> usize {
    let ts = |v: &Value| v.as_str().and_then(crate::fleet::ts);
    let from = ts(&rec["gathered_at"]).unwrap_or(now) - OPEN_DAYS * 86_400;
    let open = rec["open"].as_array().into_iter().flatten();
    open.filter(|pr| ts(&pr["updated_at"]).is_some_and(|t| t < from))
        .count()
}

/// The day's four tiles: merged, open and how many of them are old, waiting with the way to Home,
/// which answers them, and sessions.
fn tiles(rec: &Value, now: i64) -> Part {
    let n = boards::day_counts(rec);
    let waiting = boards::waiting_total(rec);
    let old = older(rec, now);
    let tile = |key: &str, value: String, hue: &'static str, sub: String| Tile {
        label: Shown::title(crate::vocab::tile(key)),
        value: Shown::note_kept(&value),
        hue,
        sub: (!sub.is_empty())
            .then(|| Run::new(&sub, Tone::Dim))
            .into_iter()
            .collect(),
        ..Tile::default()
    };
    let sessions = boards::total_sessions(rec).map_or("-".into(), |s| s.to_string());
    // Home lists what waits now, so only today's count leads there.
    let home = waiting > 0 && is_today(rec, now);
    let mut waits = tile(
        "waiting",
        waiting.to_string(),
        if waiting > 0 { "b-needs" } else { "b-done" },
        // The hubs put a space between runs, so the comma belongs to the text before the link.
        format!(
            "{} nightly, {} asks{}",
            n.nightly,
            n.asks,
            if home { "," } else { "" }
        ),
    );
    if home {
        let href = Link::to(Kind::Tab, "home").href();
        waits.sub.push(Run::link("Home answers them", href));
    }
    Part::Tiles {
        tiles: vec![
            tile(
                "merged",
                n.merged.to_string(),
                "c1",
                format!("{} repo(s)", n.repos),
            ),
            tile(
                "open",
                n.open.to_string(),
                "b-working",
                if old > 0 {
                    format!("{old} older than {OPEN_DAYS} days")
                } else {
                    String::new()
                },
            ),
            waits,
            tile("sessions", sessions, "c3", "with token use that day".into()),
        ],
    }
}

/// The fleet's session counts and unity runs as one row of tiles, then a held tile per resource
/// hold, why under it.
fn fleet_tiles(f: &serde_json::Map<String, Value>, now: i64) -> Part {
    let runs = f.get("unity_runs").and_then(Value::as_i64).unwrap_or(0);
    let count = |label: &str, value: &str| Tile {
        label: Shown::name(label),
        value: Shown::note_kept(value),
        hue: OTHER,
        ..Tile::default()
    };
    let mut tiles: Vec<Tile> = fleet_counts(f)
        .iter()
        .map(|(label, value)| count(label, value))
        .collect();
    tiles.push(count("unity runs", &runs.to_string()));
    for h in f
        .get("holds")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let since = h["since"].as_str().and_then(crate::fleet::ts);
        let why = format!(
            "since {} by {}",
            since.map_or("?".into(), |t| clock(t, now)),
            h["by"].as_str().unwrap_or("")
        );
        tiles.push(Tile {
            label: Shown::name(&format!("{} hold", h["resource"].as_str().unwrap_or(""))),
            value: Shown::name("held"),
            hue: OTHER,
            tone: Tone::Warn,
            sub: vec![Run::new(&why, Tone::Dim)],
            href: None,
        });
    }
    Part::Tiles { tiles }
}

/// The fleet's session counts, `(label, figure)`: the Sessions card's figures (`fleet.sessions`),
/// each "?" when it could not be read; an older stored day has the
/// bucket counts. Chat and other show only in a record that has them: a day stored
/// before they existed never read them, so it has no "?" for them either.
fn fleet_counts(f: &serde_json::Map<String, Value>) -> Vec<(String, String)> {
    if let Some(fig) = f.get("sessions").and_then(Value::as_object) {
        let shown = |(key, label): &(&str, &str)| match fig.get(*key) {
            Some(Value::Number(n)) => Some((label.to_string(), n.to_string())),
            None if matches!(*key, "chat" | "other") => None,
            _ => Some((label.to_string(), "?".into())),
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
    b.iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// Merges per local hour, a column per hour of the day stacked by project (the busiest take the
/// hues, the rest share Other), with the grid itself for the terminal. None when nothing merged.
pub fn by_hour(g: &HourGrid) -> Option<Chart> {
    if g.hours.is_empty() {
        return None;
    }
    let top: Vec<&str> = g
        .rows
        .iter()
        .take(SLOTS.len())
        .map(|r| r.project.as_str())
        .collect();
    let bars = (0..24u32).map(|h| hour_bar(g, &top, h)).collect();
    let mut legend = swatches(&top);
    if g.rows.len() > top.len() {
        legend.push(other_swatch());
    }
    Some(Chart {
        id: "log-hours".into(),
        go: "",
        seek: None,
        name: Shown::note_kept("Merged by hour"),
        height: 110,
        sel: String::new(),
        every: 3,
        bars,
        legend,
        unit: Unit::Count,
        phone: 0,
        numbers: Some(g.clone()),
    })
}

/// One hour's column: a segment per top project, the rest in Other, the tip naming each project.
fn hour_bar(g: &HourGrid, top: &[&str], h: u32) -> Bar {
    let i = g.hours.iter().position(|x| *x == h);
    let at: Vec<(&str, usize)> = g
        .rows
        .iter()
        .map(|r| (r.project.as_str(), i.map_or(0, |i| r.counts[i])))
        .filter(|(_, n)| *n > 0)
        .collect();
    let total: usize = at.iter().map(|(_, n)| n).sum();
    let tip: String = at.iter().map(|(p, n)| format!("\n{p} {n}")).collect();
    let mut segs: Vec<Seg> = top
        .iter()
        .zip(SLOTS)
        .map(|(p, hue)| Seg {
            v: at
                .iter()
                .find(|(q, _)| q == p)
                .map_or(0.0, |(_, n)| *n as f64),
            hue,
        })
        .collect();
    let other: usize = at
        .iter()
        .filter(|(p, _)| !top.contains(p))
        .map(|(_, n)| n)
        .sum();
    segs.push(Seg {
        v: other as f64,
        hue: OTHER,
    });
    Bar {
        key: format!("h{h}"),
        bar_label: format!("{h:02}"),
        tip: Shown::note_lines(&format!("{h:02}:00 {total} merged{tip}")),
        none: false,
        segs,
        tone: Tone::Plain,
    }
}

fn swatches(names: &[&str]) -> Vec<Swatch> {
    names
        .iter()
        .zip(SLOTS)
        .map(|(n, hue)| Swatch {
            name: Shown::name(n),
            hue,
        })
        .collect()
}

fn other_swatch() -> Swatch {
    Swatch {
        name: Shown::name("Other"),
        hue: OTHER,
    }
}

/// The day's timeline, newest first, the date dropped; none when it is empty.
fn timeline(rec: &Value) -> Option<Section> {
    let tl: Vec<&str> = rec["timeline"]
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    if tl.is_empty() {
        return None;
    }
    Some(Section {
        id: "timeline",
        head: Some(Head {
            count: Some(tl.len().to_string()),
            fold: Some(Fold::web("timeline")),
            ..Head::new("Timeline", Tone::Plain, None)
        }),
        parts: Part::lines(
            tl.iter().rev().map(|l| l.get(11..).unwrap_or(l)),
            Tone::Plain,
        ),
    })
}

/// Every recorded day as a row of numbers, newest first: the terminal's day list (Log, `h`).
pub fn days_table(hist: &[DayRow]) -> Table {
    Table {
        id: "days",
        cols: vec![
            Col::new("day", "DAY", false, 0),
            Col::new("merged", "MERGED", true, 1),
            Col::new("repos", "REPOS", true, 3),
            Col::new("sessions", "SESSIONS", true, 4),
            Col::new("ci", "CI H", true, 2),
            Col::new("areas", "AREAS", false, 5).flex(16),
        ],
        rows: hist.iter().rev().map(days_row).collect(),
        empty: Some(Shown::note_kept(NO_RECORD)),
        ..Table::default()
    }
}

fn days_row(d: &DayRow) -> Row {
    let day = NaiveDate::parse_from_str(&d.date, "%Y-%m-%d")
        .map_or(d.date.clone(), |x| x.format("%a %m-%d").to_string());
    let mut areas: Vec<(&String, &usize)> = d.areas.iter().collect();
    areas.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    let areas: Vec<String> = areas.iter().map(|(a, n)| format!("{a} {n}")).collect();
    let live = if d.live { " live" } else { "" };
    Row {
        cells: vec![
            Cell::new(&format!("{day}{live}")),
            Cell::new(&d.merged.to_string()),
            Cell::new(&d.repos.to_string()),
            Cell::new(&d.sessions.map_or("-".into(), |n| n.to_string())),
            Cell::new(
                &d.ci
                    .as_ref()
                    .map_or("-".into(), |c| format!("{:.1}", c.pool_h)),
            ),
            Cell::new(&areas.join(", ")),
        ],
        ..Row::default()
    }
}

/// The last `CHART_DAYS` recorded days as charts, `sel` (the day shown) picked: merges per day
/// stacked by area, then CI hours per day when any day has them. A bar's click shows that day.
/// None with no recorded day: the day's own section says who writes one.
pub fn history(hist: &[DayRow], sel: &str) -> Option<Section> {
    let rows = &hist[hist.len().saturating_sub(CHART_DAYS)..];
    if rows.is_empty() {
        return None;
    }
    let mut parts = vec![Part::Chart(merged_chart(rows, sel))];
    parts.extend(ci_chart(rows, sel).map(Part::Chart));
    Some(Section {
        id: "history",
        head: Some(Head::new("History", Tone::Plain, None)),
        parts,
    })
}

/// Merged PRs per day, stacked by area: the window's busiest areas take the hues, the rest Other.
fn merged_chart(rows: &[DayRow], sel: &str) -> Chart {
    let mut tot: std::collections::BTreeMap<&str, usize> = Default::default();
    for r in rows {
        for (a, n) in &r.areas {
            *tot.entry(a).or_default() += n;
        }
    }
    let mut top: Vec<(&str, usize)> = tot.into_iter().collect();
    top.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let top: Vec<&str> = top.iter().take(SLOTS.len() - 1).map(|(a, _)| *a).collect();
    let bars = rows
        .iter()
        .map(|r| {
            let mut areas: Vec<(&String, &usize)> = r.areas.iter().collect();
            areas.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
            let list: String = areas.iter().map(|(a, n)| format!("\n{a} {n}")).collect();
            let other: usize = areas
                .iter()
                .filter(|(a, _)| !top.contains(&a.as_str()))
                .map(|(_, n)| **n)
                .sum();
            let mut segs: Vec<Seg> = top
                .iter()
                .zip(SLOTS)
                .map(|(a, hue)| Seg {
                    v: r.areas.get(*a).copied().unwrap_or(0) as f64,
                    hue,
                })
                .collect();
            segs.push(Seg {
                v: other as f64,
                hue: OTHER,
            });
            let tip = format!(
                "{}: {} merged in {} repo(s){list}",
                weekday(&r.date),
                r.merged,
                r.repos
            );
            day_bar(r, tip, false, segs)
        })
        .collect();
    let mut legend = swatches(&top);
    legend.push(other_swatch());
    chart(
        "log-merged",
        "Merged per day",
        sel,
        bars,
        legend,
        Unit::Count,
    )
}

/// Runner-hours on the CI pool per day (`boards::CiDay`, ci-cost's numbers as day-log recorded
/// them): gating PRs, then the rest of the pool. A day ci-cost did not measure is a gap.
fn ci_chart(rows: &[DayRow], sel: &str) -> Option<Chart> {
    if rows.iter().all(|r| r.ci.is_none()) {
        return None;
    }
    let bars = rows
        .iter()
        .map(|r| {
            let day = weekday(&r.date);
            let Some(c) = &r.ci else {
                return day_bar(r, format!("{day}: not measured"), true, vec![]);
            };
            let p50 = c
                .gate_p50_min
                .map_or(String::new(), |m| format!(", gate p50 {m} min"));
            let tip = format!(
                "{day}: {:.1} h on the pool, {:.1} h gating, {} pool runs{p50}",
                c.pool_h, c.gate_h, c.runs
            );
            let segs = vec![
                Seg {
                    v: c.gate_h,
                    hue: SLOTS[0],
                },
                Seg {
                    v: (c.pool_h - c.gate_h).max(0.0),
                    hue: OTHER,
                },
            ];
            day_bar(r, tip, false, segs)
        })
        .collect();
    let legend = vec![
        Swatch {
            name: Shown::name("Gate"),
            hue: SLOTS[0],
        },
        Swatch {
            name: Shown::name("Rest of the pool"),
            hue: OTHER,
        },
    ];
    Some(chart(
        "log-ci",
        "CI hours per day",
        sel,
        bars,
        legend,
        Unit::Hours,
    ))
}

fn day_bar(r: &DayRow, tip: String, none: bool, segs: Vec<Seg>) -> Bar {
    Bar {
        key: r.date.clone(),
        bar_label: r.date.get(8..).unwrap_or("").to_string(),
        tip: Shown::note_lines(&tip),
        none,
        segs,
        tone: Tone::Plain,
    }
}

/// A day chart: a click on a bar sets Work's day, `wday`, which Day shows too.
fn chart(
    id: &'static str,
    name: &str,
    sel: &str,
    bars: Vec<Bar>,
    legend: Vec<Swatch>,
    unit: Unit,
) -> Chart {
    Chart {
        id: id.into(),
        go: "wday",
        seek: None,
        name: Shown::note_kept(name),
        height: 140,
        sel: sel.to_string(),
        every: 5,
        bars,
        legend,
        unit,
        phone: 0,
        numbers: None,
    }
}

#[cfg(test)]
mod tests;
