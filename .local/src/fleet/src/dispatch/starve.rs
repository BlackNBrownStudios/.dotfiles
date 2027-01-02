//! The starved-board probe's own records (status.sh's queue_twins, starve_record, starve_fresh and
//! unowned_last, plan P127): twin queue files, the branches one run took, and the last pass's
//! unowned-row count.

use fleet_base::clock;
use fleet_base::json::{self, Value};
use std::path::Path;

/// The branches `starved` marks, in the record's key order.
const BRANCHES: [&str; 10] = [
    "hold", "item", "unjudged", "fill", "failing", "stalled", "held", "twin", "rowstate",
    "checkout",
];

/// queue_twins: one line a slug two or more active queue files hold (agent-queue refuses every op
/// on such an item, so no pass starts it), sorted. A file's slug is the first `slug:` line of its
/// front matter, which ends at its first `---`.
pub fn queue_twins(queue: &Path) -> Vec<String> {
    let mut files = Vec::new();
    for state in fleet_store::queue::store::ACTIVE {
        let Ok(rd) = std::fs::read_dir(queue.join(state)) else {
            continue;
        };
        let mut names: Vec<_> = rd
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "md"))
            .filter(|p| {
                !p.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with('.'))
            })
            .collect();
        names.sort();
        files.extend(names);
    }
    if files.len() < 2 {
        return Vec::new();
    }
    let mut by: Vec<(String, Vec<String>)> = Vec::new();
    for f in &files {
        let Ok(b) = std::fs::read(f) else { continue };
        let Some(slug) = front_slug(&String::from_utf8_lossy(&b)) else {
            continue;
        };
        let at = f.to_string_lossy().into_owned();
        match by.iter_mut().find(|(s, _)| *s == slug) {
            Some((_, v)) => v.push(at),
            None => by.push((slug, vec![at])),
        }
    }
    let mut out: Vec<String> = by
        .into_iter()
        .filter(|(_, v)| v.len() > 1)
        .map(|(s, v)| {
            format!(
                "{s} is one item in {} active files: {}; agent-queue refuses every op on it, so no pass starts it: keep the right copy and delete the other",
                v.len(),
                v.join(" ")
            )
        })
        .collect();
    out.sort();
    out
}

fn front_slug(text: &str) -> Option<String> {
    for l in text.lines() {
        if l == "---" {
            return None;
        }
        if let Some(rest) = l.strip_prefix("slug:") {
            let s = rest
                .trim_start_matches(' ')
                .trim_end_matches([' ', '\t', '\r']);
            return (!s.is_empty()).then(|| s.to_string());
        }
    }
    None
}

/// starve_record: `{ts, starve_<branch>: 0|1 ..., starve_rows}` of one run's marks (one a line;
/// `row:<key>` marks count the distinct rows).
pub fn starve_record(marks: &str, now: i64) -> Value {
    let m: Vec<&str> = marks.lines().collect();
    let mut kv = vec![("ts".to_string(), Value::Num(now as f64))];
    for b in BRANCHES {
        let on = if m.contains(&b) { 1.0 } else { 0.0 };
        kv.push((format!("starve_{b}"), Value::Num(on)));
    }
    let mut rows: Vec<&str> = m
        .iter()
        .copied()
        .filter(|x| x.starts_with("row:"))
        .collect();
    rows.sort_unstable();
    rows.dedup();
    kv.push(("starve_rows".to_string(), Value::Num(rows.len() as f64)));
    Value::Obj(kv)
}

/// starve_fresh: the record without its ts, when it is newer than `min` * 2 minutes; None else, and
/// for a record that does not parse.
pub fn starve_fresh(rec: &str, now: f64, min: f64) -> Option<Value> {
    let v = json::parse(rec)?;
    if v.at("ts").as_f64()? < now - min * 120.0 {
        return None;
    }
    match v {
        Value::Obj(kv) => Some(Value::Obj(
            kv.into_iter().filter(|(k, _)| k != "ts").collect(),
        )),
        _ => None,
    }
}

/// unowned_last: the newest record of the log's last 20 lines that counts board_unowned_rows (so a
/// torn last append still finds one), with its age; `stale` is the minutes past which it is old.
pub fn unowned_last(log: &str, label: &str, now: i64, stale: i64) -> String {
    let lines: Vec<&str> = log.lines().collect();
    let tail = &lines[lines.len().saturating_sub(20)..];
    let last = tail
        .iter()
        .rev()
        .filter_map(|l| json::parse(l))
        .find(|v| matches!(v, Value::Obj(_)) && v.at("board_unowned_rows").as_f64().is_some());
    let Some(r) = last else {
        return format!("no last-pass count either: {label} has no usable record");
    };
    let age = match r
        .at("ts")
        .as_str()
        .and_then(|t| clock::from_utc_iso(t).ok())
    {
        None => "age unknown".to_string(),
        Some(t) => {
            let m = (now - t).div_euclid(60).max(0);
            format!("{m} min ago{}", if m > stale { ", stale" } else { "" })
        }
    };
    format!(
        "last pass: board_unowned_rows={} at {}, {age}{} (the synced KPI log {label})",
        r.at("board_unowned_rows").to_json(),
        r.at("ts").text(),
        if r.at("over").truthy() {
            ", above its bar"
        } else {
            ""
        }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("fleet-starve-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn twins_are_slugs_two_active_files_hold() {
        let q = tmp("twins");
        for (dir, name, body) in [
            ("queued", "a.md", "slug: twin \nproject: p\n---\nbody\n"),
            ("running", "b.md", "project: p\nslug: twin\n"),
            ("review", "c.md", "slug: solo\n"),
            ("done", "d.md", "slug: twin\n"),
            ("queued", "e.md", "---\nslug: twin\n"),
        ] {
            std::fs::create_dir_all(q.join(dir)).unwrap();
            std::fs::write(q.join(dir).join(name), body).unwrap();
        }
        let out = queue_twins(&q);
        assert_eq!(out.len(), 1, "{out:?}");
        let (a, b) = (q.join("queued/a.md"), q.join("running/b.md"));
        assert!(out[0].starts_with(&format!(
            "twin is one item in 2 active files: {} {};",
            a.display(),
            b.display()
        )));
        // NEGATIVE CONTROL: a done file and a slug past the front matter are no twin
        std::fs::remove_file(&b).unwrap();
        assert!(queue_twins(&q).is_empty());
        std::fs::remove_dir_all(&q).unwrap();
    }

    #[test]
    fn a_record_marks_each_branch_and_counts_distinct_rows() {
        let r = starve_record("hold\nrow:a\ntwin\nrow:a\nrow:b\n", 100);
        assert_eq!(
            r.to_json(),
            "{\"ts\":100,\"starve_hold\":1,\"starve_item\":0,\"starve_unjudged\":0,\"starve_fill\":0,\"starve_failing\":0,\"starve_stalled\":0,\"starve_held\":0,\"starve_twin\":1,\"starve_rowstate\":0,\"starve_checkout\":0,\"starve_rows\":2}"
        );
        // NEGATIVE CONTROL: no marks set no branch
        assert!(!starve_record("", 100).to_json().contains(":1,"));
    }

    #[test]
    fn a_fresh_record_drops_its_ts_and_a_stale_one_is_none() {
        let rec = "{\"ts\":1000,\"starve_hold\":1}";
        assert_eq!(
            starve_fresh(rec, 1100.0, 1.0).unwrap().to_json(),
            "{\"starve_hold\":1}"
        );
        // NEGATIVE CONTROL: past min * 120 seconds, or torn, it reads as nothing
        assert!(starve_fresh(rec, 1121.0, 1.0).is_none());
        assert!(starve_fresh("{\"ts\":", 1000.0, 1.0).is_none());
    }

    #[test]
    fn unowned_last_reads_the_newest_counted_record_and_its_age() {
        let t = clock::from_utc_iso("2026-12-20T00:00:00Z").unwrap();
        let log = "{\"ts\":\"2026-12-19T23:00:00Z\",\"board_unowned_rows\":4}\n\
                   {\"ts\":\"2026-12-20T00:00:00Z\",\"board_unowned_rows\":1,\"over\":true}\n\
                   {\"ts\":\"2026-12-20T00:10:00Z\"}\n{\"torn\":";
        assert_eq!(
            unowned_last(log, "L", t + 600, 5),
            "last pass: board_unowned_rows=1 at 2026-12-20T00:00:00Z, 10 min ago, stale, above its bar (the synced KPI log L)"
        );
        let odd = "{\"ts\":\"yesterday\",\"board_unowned_rows\":0}\n";
        assert_eq!(
            unowned_last(odd, "L", t, 5),
            "last pass: board_unowned_rows=0 at yesterday, age unknown (the synced KPI log L)"
        );
        // NEGATIVE CONTROL: no record with a count says so
        assert_eq!(
            unowned_last("{\"ts\":1}\n", "L", t, 5),
            "no last-pass count either: L has no usable record"
        );
    }
}
