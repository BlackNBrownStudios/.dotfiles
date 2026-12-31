//! `day-log`'s records: one day's tiles and merge grid, and the Log tab's history charts.

use std::path::Path;

use super::HISTORY_MAX_DAYS;
use serde::Serialize;
use serde_json::Value;

/// A day name the API accepts: exactly `YYYY-MM-DD`, so it can never name another file.
pub fn is_day(s: &str) -> bool {
    s.len() == 10
        && s.char_indices().all(|(i, c)| {
            if i == 4 || i == 7 {
                c == '-'
            } else {
                c.is_ascii_digit()
            }
        })
}

/// Every day that has a record, oldest first.
pub fn days(dir: &Path) -> Vec<String> {
    let mut d: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter_map(|e| {
                    agent_core::paths::strip_suffix(
                        e.file_name().to_str()?,
                        agent_core::paths::JSON,
                    )
                    .map(String::from)
                })
                .filter(|n| is_day(n))
                .collect()
        })
        .unwrap_or_default();
    d.sort();
    d
}

/// One day of the Log tab's history charts, from that day's record.
#[derive(Serialize, Debug, PartialEq)]
pub struct DayRow {
    pub date: String,
    pub live: bool,
    pub merged: usize,
    /// Merged PRs per `area`, the coarse grouping `~/.config/areas/groups` assigns.
    pub areas: std::collections::BTreeMap<String, usize>,
    pub repos: usize,
    /// The `TOTAL` row of `usage`, when the day has one.
    pub sessions: Option<u64>,
    /// The day's CI time, when `ci-cost` measured any repo that day.
    pub ci: Option<CiDay>,
}

/// One day of CI time, summed over every repo whose `ci.repos.<repo>.cost` the record holds
/// (`day-log` copies it from `scripts/ci/ci-cost.py --json`); a cost with no pool hours is not a
/// measurement. Hours are runner-hours.
#[derive(Serialize, Debug, PartialEq)]
pub struct CiDay {
    /// Every job on the self-hosted pool.
    pub pool_h: f64,
    /// The share of `pool_h` spent gating PRs.
    pub gate_h: f64,
    /// Runs on the pool, ci-cost's `runs` (not the repo's every workflow run).
    pub runs: u64,
    /// Median gate wall time in minutes, of the repo that gated the most; a median does not sum.
    pub gate_p50_min: Option<f64>,
}

fn ci_day(rec: &Value) -> Option<CiDay> {
    let costs: Vec<&Value> = rec["ci"]["repos"]
        .as_object()?
        .values()
        .map(|r| &r["cost"])
        .filter(|c| c["hours"]["pool"].is_number())
        .collect();
    if costs.is_empty() {
        return None;
    }
    // Rounded to the hundredth ci-cost writes, so a sum does not print float noise.
    let hours = |k: &str| {
        (costs
            .iter()
            .filter_map(|c| c["hours"][k].as_f64())
            .sum::<f64>()
            * 100.0)
            .round()
            / 100.0
    };
    let busiest = costs
        .iter()
        .map(|c| &c["gate"]["wall"])
        .filter_map(|w| Some((w["n"].as_u64().filter(|&n| n > 0)?, w)))
        .max_by_key(|&(n, _)| n);
    Some(CiDay {
        pool_h: hours("pool"),
        gate_h: hours("gate"),
        runs: costs.iter().filter_map(|c| c["runs"].as_u64()).sum(),
        gate_p50_min: busiest.and_then(|(_, w)| w["p50"].as_f64()),
    })
}

/// The day's sessions: its `usage` `TOTAL` row's, None when the record has none.
pub fn total_sessions(rec: &Value) -> Option<u64> {
    let u = rec["usage"].as_array()?;
    u.iter().find(|r| r["project"] == "TOTAL")?["sessions"].as_u64()
}

pub fn day_row(date: &str, rec: &Value) -> DayRow {
    let merged = rec["merged"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let mut areas = std::collections::BTreeMap::new();
    let mut repos = std::collections::BTreeSet::new();
    for pr in merged {
        *areas
            .entry(pr["area"].as_str().unwrap_or("other").to_string())
            .or_insert(0) += 1;
        if let Some(r) = pr["repo"].as_str() {
            repos.insert(r);
        }
    }
    DayRow {
        date: date.into(),
        live: rec["live"].as_bool().unwrap_or(false),
        merged: merged.len(),
        areas,
        repos: repos.len(),
        sessions: total_sessions(rec),
        ci: ci_day(rec),
    }
}

/// The project a merged PR counts under: the `project` day-log writes, or for a record from
/// before it did, its repo, each read through the name index (`project_map::canonical`), so an
/// old spelling counts under today's key.
pub fn pr_project(pr: &Value) -> String {
    let name = [&pr["project"], &pr["repo"]]
        .into_iter()
        .filter_map(Value::as_str)
        .map(project_map::canonical)
        .find(|p| !p.is_empty());
    name.unwrap_or_else(|| "other".into())
}

/// A day's merges per project per local hour, the one grid the Log tabs of both surfaces draw.
#[derive(Serialize, Debug, Clone, PartialEq, Default)]
pub struct HourGrid {
    /// Local hours of the day, first to last hour with a merge; empty when nothing merged.
    pub hours: Vec<u32>,
    /// One row per project, most merges first, then by name.
    pub rows: Vec<HourRow>,
    /// Merges per hour across every project, in `hours` order.
    pub total: Vec<usize>,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct HourRow {
    pub project: String,
    /// Merges per hour, in `hours` order.
    pub counts: Vec<usize>,
    pub total: usize,
}

/// `rec`'s merged PRs bucketed by the hour they merged in `tz`. A PR whose `merged_at` does not
/// parse is left out of the grid.
pub fn merges_by_hour<Tz: chrono::TimeZone>(rec: &Value, tz: &Tz) -> HourGrid {
    use chrono::Timelike;
    let mut per: std::collections::BTreeMap<String, [usize; 24]> = Default::default();
    for pr in rec["merged"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
        let Some(at) = pr["merged_at"]
            .as_str()
            .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        else {
            continue;
        };
        per.entry(pr_project(pr)).or_insert([0; 24])[at.with_timezone(tz).hour() as usize] += 1;
    }
    let mut all = [0usize; 24];
    for c in per.values() {
        for (a, n) in all.iter_mut().zip(c) {
            *a += n;
        }
    }
    let (Some(a), Some(b)) = (
        all.iter().position(|n| *n > 0),
        all.iter().rposition(|n| *n > 0),
    ) else {
        return HourGrid::default();
    };
    let mut rows: Vec<HourRow> = per
        .into_iter()
        .map(|(project, c)| HourRow {
            project,
            counts: c[a..=b].to_vec(),
            total: c.iter().sum(),
        })
        .collect();
    rows.sort_by(|x, y| {
        y.total
            .cmp(&x.total)
            .then_with(|| x.project.cmp(&y.project))
    });
    HourGrid {
        hours: (a as u32..=b as u32).collect(),
        rows,
        total: all[a..=b].to_vec(),
    }
}

/// One project's slice of a day's [`HourGrid`]: the grid's own `hours`, and this project's
/// `counts` and `total` in them. Empty (`total` 0) when the project merged nothing that day.
#[derive(Serialize, Clone, Debug, PartialEq, Default)]
pub struct ProjectHours {
    pub hours: Vec<u32>,
    pub counts: Vec<usize>,
    pub total: usize,
}

/// `project`'s row of `grid`, read out of the one grid `merges_by_hour` built, so a project's own
/// page buckets nothing itself.
pub fn project_hours(grid: &HourGrid, project: &str) -> ProjectHours {
    // The grid's rows are keyed by `pr_project`, through the name index; look up the same way.
    let project = project_map::canonical(project);
    grid.rows
        .iter()
        .find(|r| r.project == project)
        .map(|r| ProjectHours {
            hours: grid.hours.clone(),
            counts: r.counts.clone(),
            total: r.total,
        })
        .unwrap_or_default()
}

/// How many lines a day record's `waiting` holds (nightly reds, needs, asks): the one count the
/// Day page's waiting tile shows in both hubs; Home is where they are answered.
pub fn waiting_total(rec: &Value) -> usize {
    ["main", "needs", "asks"]
        .iter()
        .map(|k| rec["waiting"][*k].as_array().map_or(0, Vec::len))
        .sum()
}

/// The counts a day record's tiles and head line show, so no surface counts the arrays itself:
/// merged PRs, the repos they landed in, open PRs, and the `waiting` split (nightly reds, asks).
#[derive(Debug, Default, PartialEq)]
pub struct DayCounts {
    pub merged: usize,
    pub repos: usize,
    pub open: usize,
    pub nightly: usize,
    pub asks: usize,
}

pub fn day_counts(rec: &Value) -> DayCounts {
    let len = |v: &Value| v.as_array().map_or(0, Vec::len);
    let repos: std::collections::BTreeSet<&str> = rec["merged"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|m| m["repo"].as_str().unwrap_or(""))
        .collect();
    DayCounts {
        merged: len(&rec["merged"]),
        repos: repos.len(),
        open: len(&rec["open"]),
        nightly: len(&rec["waiting"]["main"]),
        asks: len(&rec["waiting"]["asks"]),
    }
}

fn read_day(dir: &Path, day: &str) -> Option<Value> {
    let raw = std::fs::read_to_string(dir.join(format!("{day}.json"))).ok()?;
    serde_json::from_str(&raw).ok()
}

/// A day's record as `day-log` wrote it, or the latest day's when `day` is None.
pub fn record(dir: &Path, day: Option<&str>) -> Option<Value> {
    let day = match day {
        Some(d) => d.to_string(),
        None => days(dir).pop()?,
    };
    read_day(dir, &day)
}

/// One row for each of the last `n` recorded days, oldest first. A record that does not parse
/// is skipped, not fatal: `day-log` replaces today's file by a rename, so a half-written one is
/// never read.
pub fn history(dir: &Path, n: usize) -> Vec<DayRow> {
    let all = days(dir);
    let skip = all.len().saturating_sub(n.min(HISTORY_MAX_DAYS));
    all[skip..]
        .iter()
        .filter_map(|d| Some(day_row(d, &read_day(dir, d)?)))
        .collect()
}
