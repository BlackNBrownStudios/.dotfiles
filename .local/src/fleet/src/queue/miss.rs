//! `agent-queue lock-miss`: the lock timeouts the miss log holds in a window, against a bound,
//! with the latest one's command, caller and holder. A miss is a line in a file, no event, so
//! the queue-lock-miss watch samples this rate. Lines carry UTC (`date -u -Is`) and the log syncs
//! with the store, so lines from every host compare as strings against a UTC cutoff.

use crate::json::{self, Value};

/// What the report found: the misses since the cutoff, and the line naming the latest.
#[derive(Debug, PartialEq)]
pub struct Report {
    pub count: usize,
    pub latest: Option<String>,
}

/// The pids holding .lock in a miss line's `locks`, writers before readers; a waiter never.
fn holders(line: &Value) -> Vec<f64> {
    let held: Vec<(bool, f64)> = line
        .get("locks")
        .map_or(&[][..], Value::items)
        .iter()
        .filter_map(|l| {
            let l = l.as_str()?;
            if !l.starts_with(".lock holds") {
                return None;
            }
            let w: Vec<&str> = l.split(' ').collect();
            Some((w.get(2) == Some(&"WRITE"), w.get(3)?.parse::<f64>().ok()?))
        })
        .collect();
    let writers = held.iter().filter(|(w, _)| *w);
    let readers = held.iter().filter(|(w, _)| !*w);
    writers.chain(readers).map(|(_, p)| *p).collect()
}

/// `<ts>: <cmd> from <caller>[, held by <pid> <cmd>]` for one miss line.
fn describe(line: &Value) -> String {
    let field = |k: &str| line.get(k).map_or("null".into(), Value::text);
    let procs = line.get("procs").map_or(&[][..], Value::items);
    let who = holders(line).into_iter().find_map(|p| {
        procs
            .iter()
            .find(|pr| matches!(pr.get("pid"), Some(Value::Num(n)) if *n == p))
            .map(|pr| {
                format!(
                    "{} {}",
                    json::num(p),
                    pr.get("cmd").map_or("null".into(), Value::text)
                )
            })
    });
    format!(
        "{}: {} from {}{}",
        field("ts"),
        field("cmd"),
        field("caller"),
        who.map_or(String::new(), |w| format!(", held by {w}"))
    )
}

/// The misses in `text` (the rotated log, then the log) at or after `cut`. A line that is not a
/// JSON object is no miss.
pub fn report(text: &str, cut: &str) -> Report {
    let hits: Vec<Value> = text
        .lines()
        .filter_map(json::parse)
        .filter(|v| matches!(v, Value::Obj(_)))
        .filter(|v| v.get("ts").and_then(Value::as_str).unwrap_or("") >= cut)
        .collect();
    Report {
        count: hits.len(),
        latest: hits.last().map(describe),
    }
}

/// The report's one line: `<n> queue lock misses in the last <h>h (bound <max>)[; the latest at
/// <describe> (<log>)]`.
pub fn line(r: &Report, hours: &str, max: &str, log: &str) -> String {
    let mut s = format!(
        "{} queue lock misses in the last {hours}h (bound {max})",
        r.count
    );
    if let (true, Some(l)) = (r.count > 0, &r.latest) {
        s.push_str(&format!("; the latest at {l} ({log})"));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    const HELD: &str = r#"{"ts":"2026-12-07T10:00:00+00:00","cmd":"agent-queue show x","caller":"hub","locks":[".gate holds WRITE 11",".lock holds READ 9",".lock waits READ 12",".lock holds WRITE 13"],"procs":[{"file":".gate","pid":11,"cmd":"flock"},{"file":".lock","pid":12,"cmd":"agent-queue list"},{"file":".lock","pid":9,"cmd":"agent-queue show y"},{"file":".lock","pid":13,"cmd":"agent-queue add --plan p"}]}"#;

    #[test]
    fn counts_from_the_cutoff_and_names_the_latest() {
        let text = [
            r#"{"ts":"2026-12-07T07:00:00+00:00","cmd":"old","caller":"hub"}"#,
            "not json",
            "[1]",
            r#"{"ts":"2026-12-07T09:30:00+00:00","cmd":"agent-queue list","caller":"hub"}"#,
            r#"{"cmd":"no ts","caller":"x"}"#,
            r#"{"ts":"2026-12-07T09:40:00+00:00","cmd":"agent-queue add","caller":"dispatch"}"#,
        ]
        .join("\n");
        let r = report(&text, "2026-12-07T09:00:00+00:00");
        assert_eq!(r.count, 2);
        assert_eq!(
            line(&r, "1", "3", "/q/lock-miss.jsonl"),
            "2 queue lock misses in the last 1h (bound 3); the latest at 2026-12-07T09:40:00+00:00: agent-queue add from dispatch (/q/lock-miss.jsonl)"
        );
        assert_eq!(report(&text, "").count, 4);
        let none = report("", "x");
        assert_eq!(
            line(&none, "1", "3", "l"),
            "0 queue lock misses in the last 1h (bound 3)"
        );
    }

    #[test]
    fn the_holder_is_the_writer_before_a_reader_never_a_waiter() {
        let r = report(HELD, "2026-12-07T09:00:00+00:00");
        assert_eq!(
            r.latest.as_deref(),
            Some("2026-12-07T10:00:00+00:00: agent-queue show x from hub, held by 13 agent-queue add --plan p")
        );
        let reader_only = HELD.replace(".lock holds WRITE 13", ".lock waits WRITE 13");
        let r = report(&reader_only, "");
        assert!(r
            .latest
            .unwrap()
            .ends_with(", held by 9 agent-queue show y"));
        let gone = HELD
            .replace("\"pid\":13", "\"pid\":14")
            .replace("\"pid\":9", "\"pid\":8");
        assert!(report(&gone, "").latest.unwrap().ends_with("from hub"));
    }
}
