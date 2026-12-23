//! fleet-sessions' read of what will wake a session by itself, from its transcript: a recurring or
//! one-shot cron (CronCreate), the last ScheduleWakeup, or an armed Monitor. Each lives only in the
//! Claude process that made it, so a job made before the known start of that process is gone, while
//! a durable cron outlives it. The transcript is the only record: a session-only job is never
//! written to disk and no event names it. Only the lines naming one are parsed (7 ms on a 43 MB
//! transcript, so no cache); api-request lines repeat the conversation and are skipped. 2026-11-19:
//! d4b20268 waited on its 04:33 sprint-cut cron and was closed at 01:03 as quiet (ar-3598).

use super::facts::lines;
use fleet_base::clock;
use fleet_base::json::{self, Value};
use std::collections::HashSet;

/// The words a transcript line must hold to name a wake or its end.
const MARKS: [&str; 8] = [
    "Scheduled recurring job",
    "Scheduled one-shot task",
    "Cancelled job",
    "scheduled_task_fire",
    "Monitor started (task",
    "Successfully stopped task",
    "<task-id>",
    "\"name\":\"ScheduleWakeup\",\"input\"",
];
/// A start time older than any job: with no known start, no session-only job counts.
const NO_START: f64 = 9_999_999_999.0; // mechanism: a sentinel past any real start time
/// How long a recurring cron, a persistent Monitor or a timeless one-shot lives: 7 days.
const WEEK: f64 = 604_800.0; // mechanism: Claude Code expires its scheduled jobs after 7 days

/// One wake: its kind (cron, once, wakeup, monitor), when it was made, when a cron last fired,
/// whether it outlives the process, and when it is due (a Monitor: when it expires).
#[derive(Clone, Debug, PartialEq)]
struct Wake {
    kind: &'static str,
    ts: f64,
    fired: f64,
    durable: bool,
    at: Option<f64>,
}

/// What one transcript value says, in the order it says it.
enum Event {
    Result { ts: f64, c: String, r: Value },
    Fire { ts: f64, id: String },
    Wakeup { ts: f64, wake: Value },
    End(Vec<String>),
}

/// A transcript timestamp in epoch seconds, its fraction dropped; 0 when it does not read as one.
fn epoch(v: &Value) -> f64 {
    let s = v.as_str().unwrap_or("");
    let s = match s.strip_suffix('Z').and_then(|b| b.rsplit_once('.')) {
        Some((head, frac)) if !frac.is_empty() && frac.bytes().all(|c| c.is_ascii_digit()) => {
            format!("{head}Z")
        }
        _ => s.to_string(),
    };
    clock::from_utc_iso(&s).map_or(0.0, |t| t as f64)
}

/// A number in seconds or milliseconds, as jq's `tonumber? // 0`.
fn secs(v: &Value) -> f64 {
    match v {
        Value::Str(s) => s.trim().parse().ok(),
        _ => v.as_f64(),
    }
    .filter(|n: &f64| n.is_finite())
    .unwrap_or(0.0)
}

/// A tool_result's content as text: an array's parts' text joined by spaces.
fn content_text(v: &Value) -> String {
    match v {
        Value::Arr(items) => {
            let parts: Vec<String> = items
                .iter()
                .map(|p| match p.at("text") {
                    Value::Null | Value::Bool(false) => String::new(),
                    t => t.text(),
                })
                .collect();
            parts.join(" ")
        }
        Value::Str(s) => s.clone(),
        other => other.to_json(),
    }
}

/// The ids of the tasks a `<task-notification>` in `text` ends: each `<task-id>` followed by a
/// `<status>` other than running.
fn ended_ids(text: &str) -> Vec<String> {
    let field = |s: &str, tag: &str| -> Option<(String, usize)> {
        let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
        let body = s.strip_prefix(&open)?;
        let n = body.find('<')?;
        (n > 0 && body[n..].starts_with(&close))
            .then(|| (body[..n].to_string(), open.len() + n + close.len()))
    };
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(i) = text[pos..].find("<task-id>").map(|i| pos + i) {
        let Some((id, len)) = field(&text[i..], "task-id") else {
            pos = i + 1;
            continue;
        };
        let after = i + len;
        let status = text[after..].match_indices("<status>").find_map(|(j, _)| {
            field(&text[after + j..], "status").map(|(s, l)| (s, after + j + l))
        });
        let Some((status, end)) = status else {
            pos = i + 1;
            continue;
        };
        if status != "running" {
            out.push(id);
        }
        pos = end;
    }
    out
}

/// The events of one transcript value, in jq's order: tool results, a cron fire, ScheduleWakeup
/// calls, then the tasks it ends.
fn events(v: &Value) -> Vec<Event> {
    let mut out = Vec::new();
    let ty = v.at("type").as_str().unwrap_or("");
    let content = v.at("message").at("content").items();
    if ty == "user" {
        let ts = epoch(v.at("timestamp"));
        let r = match v.at("toolUseResult") {
            o @ Value::Obj(_) => o.clone(),
            _ => Value::Obj(Vec::new()),
        };
        for c in content
            .iter()
            .filter(|c| c.at("type").as_str() == Some("tool_result"))
        {
            out.push(Event::Result {
                ts,
                c: content_text(c.at("content")),
                r: r.clone(),
            });
        }
    }
    if ty == "system" && v.at("subtype").as_str() == Some("scheduled_task_fire") {
        if let Some(id) = v.at("taskId").as_str() {
            out.push(Event::Fire {
                ts: epoch(v.at("timestamp")),
                id: id.to_string(),
            });
        }
    }
    if ty == "assistant" {
        let ts = epoch(v.at("timestamp"));
        for c in content.iter().filter(|c| {
            c.at("type").as_str() == Some("tool_use")
                && c.at("name").as_str() == Some("ScheduleWakeup")
        }) {
            let wake = match c.at("input") {
                Value::Null | Value::Bool(false) => Value::Obj(Vec::new()),
                i => i.clone(),
            };
            out.push(Event::Wakeup { ts, wake });
        }
    }
    if matches!(ty, "user" | "queue-operation" | "attachment" | "system") {
        let ids = ended_ids(&v.to_json());
        if !ids.is_empty() {
            out.push(Event::End(ids));
        }
    }
    out
}

/// The id after `prefix` at the start of `c`, made of `ok` characters; None when there is none.
fn id_after(c: &str, prefix: &str, ok: fn(char) -> bool) -> Option<String> {
    let rest = c.strip_prefix(prefix)?;
    let id: String = rest.chars().take_while(|&ch| ok(ch)).collect();
    (!id.is_empty()).then_some(id)
}

fn hex(c: char) -> bool {
    matches!(c, '0'..='9' | 'a'..='f')
}

fn alnum(c: char) -> bool {
    matches!(c, '0'..='9' | 'a'..='z')
}

/// The wakes in order of first mention, keyed by id ("wakeup" for the one ScheduleWakeup), and the
/// ids a notification or TaskStop ended.
#[derive(Default)]
struct Book {
    wakes: Vec<(String, Wake)>,
    ended: HashSet<String>,
}

impl Book {
    fn set(&mut self, id: String, w: Wake) {
        match self.wakes.iter_mut().find(|(k, _)| *k == id) {
            Some(slot) => slot.1 = w,
            None => self.wakes.push((id, w)),
        }
    }

    fn del(&mut self, id: &str) {
        self.wakes.retain(|(k, _)| k != id);
    }

    fn result(&mut self, ts: f64, c: &str, r: &Value) {
        let durable = !c.contains("Session-only");
        let stop = c.strip_prefix("{\"message\":\"").unwrap_or(c);
        if let Some(id) = id_after(stop, "Successfully stopped task: ", alnum) {
            self.ended.insert(id);
        } else if let Some(id) = id_after(c, "Scheduled recurring job ", hex) {
            self.set(
                id,
                Wake {
                    kind: "cron",
                    ts,
                    fired: 0.0,
                    durable,
                    at: None,
                },
            );
        } else if let Some(id) = id_after(c, "Scheduled one-shot task ", hex) {
            let at = r.at("nextFireAt").as_f64().map(|n| (n / 1000.0).floor());
            self.set(
                id,
                Wake {
                    kind: "once",
                    ts,
                    fired: 0.0,
                    durable,
                    at,
                },
            );
        } else if let Some(id) = id_after(c, "Monitor started (task ", alnum) {
            let ms = match r.at("timeoutMs") {
                Value::Null | Value::Bool(false) => 300_000.0,
                t => secs(t),
            };
            let at = (r.at("persistent") != &Value::Bool(true)).then(|| ts + (ms / 1000.0).floor());
            self.set(
                id,
                Wake {
                    kind: "monitor",
                    ts,
                    fired: 0.0,
                    durable: false,
                    at,
                },
            );
        } else if let Some(id) = id_after(c, "Cancelled job ", hex) {
            self.del(&id);
        }
    }

    fn apply(&mut self, e: Event) {
        match e {
            Event::Fire { ts, id } => match self.wakes.iter_mut().find(|(k, _)| *k == id) {
                Some((_, w)) if w.kind == "once" => self.del(&id),
                Some((_, w)) => w.fired = ts,
                None => {}
            },
            Event::End(ids) => self.ended.extend(ids),
            Event::Wakeup { ts, wake } => {
                if wake.at("stop") == &Value::Bool(true) {
                    self.del("wakeup");
                } else {
                    let delay = secs(wake.at("delaySeconds")).clamp(60.0, 3600.0);
                    let w = Wake {
                        kind: "wakeup",
                        ts,
                        fired: 0.0,
                        durable: false,
                        at: Some(ts + delay),
                    };
                    self.set("wakeup".into(), w);
                }
            }
            Event::Result { ts, c, r } => self.result(ts, &c, &r),
        }
    }
}

/// Whether wake `w` is pending at `now` for a Claude process started at `since`.
fn pending(w: &Wake, since: f64, now: f64) -> bool {
    let due = |w: &Wake| w.at.map_or(w.ts > now - WEEK, |at| at > now);
    match w.kind {
        "cron" => (w.durable || w.ts >= since || w.fired >= since) && w.ts > now - WEEK,
        "once" => (w.durable || w.ts >= since) && due(w),
        _ => w.ts >= since && due(w),
    }
}

/// What will wake the session of transcript `tx` by itself, soonest first: one line
/// "<kind>\t<id, - for a ScheduleWakeup>\t<epoch due, - when none>" per pending wake. `since` is
/// the Claude process's start epoch (anything else: unknown, so no session-only job counts).
pub fn pending_wakes(tx: &str, since: &str, now: f64) -> Vec<String> {
    let since = if !since.is_empty() && since.bytes().all(|c| c.is_ascii_digit()) {
        since.parse().unwrap_or(NO_START)
    } else {
        NO_START
    };
    let mut book = Book::default();
    let vals = lines(tx)
        .filter(|l| {
            MARKS.iter().any(|m| l.contains(m)) && !l.starts_with("{\"type\":\"api-request")
        })
        .filter_map(json::parse)
        .filter(|v| matches!(v, Value::Obj(_)));
    for e in vals.flat_map(|v| events(&v)) {
        book.apply(e);
    }
    let Book { wakes, ended } = book;
    let mut live: Vec<(String, Wake)> = wakes
        .into_iter()
        .filter(|(id, w)| w.kind != "monitor" || !ended.contains(id))
        .filter(|(_, w)| pending(w, since, now))
        .collect();
    live.sort_by(|a, b| {
        a.1.at
            .unwrap_or(NO_START)
            .total_cmp(&b.1.at.unwrap_or(NO_START))
    });
    live.into_iter()
        .map(|(id, w)| {
            let id = if w.kind == "wakeup" {
                "-".to_string()
            } else {
                id
            };
            let at = w.at.map_or("-".to_string(), json::num);
            format!("{}\t{id}\t{at}", w.kind)
        })
        .collect()
}

/// The soonest of `pending_wakes` lines `wakes` in words ("a one-shot cron a318 at Fri 23:13"),
/// with "+N more" when there are others; None for none.
pub fn wake_phrase(wakes: &str) -> Option<String> {
    let mut first: Option<String> = None;
    let mut n = 0;
    for line in lines(wakes) {
        let mut f = line.splitn(3, '\t');
        let (kind, id, at) = (
            f.next().unwrap_or(""),
            f.next().unwrap_or(""),
            f.next().unwrap_or(""),
        );
        if kind.is_empty() {
            continue;
        }
        n += 1;
        if first.is_some() {
            continue;
        }
        let when = match at.trim().parse::<f64>() {
            Ok(t) if at != "-" => clock::local_hm(t.floor() as i64),
            _ => String::new(),
        };
        let at_when = |word: &str| {
            if when.is_empty() {
                String::new()
            } else {
                format!(" {word} {when}")
            }
        };
        first = match kind {
            "cron" => Some(format!("a recurring cron {id}")),
            "once" => Some(format!("a one-shot cron {id}{}", at_when("at"))),
            "wakeup" => Some(format!("a ScheduleWakeup{}", at_when("at"))),
            "monitor" => Some(format!("a Monitor {id}{}", at_when("until"))),
            _ => None,
        };
    }
    let first = first?;
    Some(if n > 1 {
        format!("{first}, +{} more", n - 1)
    } else {
        first
    })
}

/// A session's wake facts, as `wake_facts` prints them.
pub struct Plan<'a> {
    /// minutes the pane has been idle
    pub idle: &'a str,
    /// the plan's phase count, `<done>/<total>` or -
    pub phases: &'a str,
    pub done: &'a str,
    pub total: &'a str,
    /// the phase's queue state (`queued:<slug>` when an item holds it)
    pub pq: &'a str,
}

/// "<wake>\t<cron>": what will wake the session by itself in words (`wake_phrase`, - for none),
/// which keeps it open, and yes when an idle session (`idle_min` minutes or more) whose plan has a
/// phase no item holds may be running it in place by a live recurring cron, else -. Any such cron
/// counts, not only one naming the plan: closing the session ends its crons, so it is not finished.
/// A one-shot is not in-place work.
pub fn wake_facts(tx: &str, since: &str, now: f64, idle_min: i64, p: &Plan) -> String {
    let wakes = pending_wakes(tx, since, now);
    let wake = wake_phrase(&wakes.join("\n")).unwrap_or_else(|| "-".into());
    let int = |s: &str| s.trim().parse::<i64>().ok();
    let behind = matches!((int(p.done), int(p.total)), (Some(d), Some(t)) if d < t);
    let cron = int(p.idle).is_some_and(|i| i >= idle_min)
        && p.phases.contains('/')
        && behind
        && !p.pq.starts_with("queued:")
        && wakes.iter().any(|w| w.starts_with("cron\t"));
    format!("{wake}\t{}", if cron { "yes" } else { "-" })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(ts: &str, c: &str, r: &str) -> String {
        format!(
            r#"{{"type":"user","timestamp":"{ts}","toolUseResult":{r},"message":{{"content":[{{"type":"tool_result","tool_use_id":"t","content":{}}}]}}}}"#,
            json::quote(c)
        )
    }

    fn at(iso: &str) -> f64 {
        clock::from_utc_iso(iso).unwrap() as f64
    }

    fn stamp(iso: &str) -> String {
        clock::from_utc_iso(iso).unwrap().to_string()
    }

    #[test]
    fn ended_ids_reads_each_task_whose_status_is_not_running() {
        let t = r"<task-id>a</task-id>\n<status>running</status> <task-id>b</task-id>x<status>completed</status>";
        assert_eq!(ended_ids(t), vec!["b"]);
        assert!(ended_ids("<task-id>c</task-id> no status").is_empty());
    }

    #[test]
    fn a_cron_lives_after_the_start_until_cancelled() {
        let start = &stamp("2026-11-14T00:00:00Z");
        let now = at("2026-11-16T12:00:00Z");
        let mut tx = result(
            "2026-11-15T10:00:00.123Z",
            "Scheduled recurring job a6a8114f (Every hour). Session-only.",
            "{}",
        );
        assert_eq!(pending_wakes(&tx, start, now), vec!["cron\ta6a8114f\t-"]);
        assert!(pending_wakes(&tx, "-", now).is_empty());
        tx += "\n";
        tx += &result("2026-11-15T20:00:00Z", "Cancelled job a6a8114f.", "{}");
        assert!(pending_wakes(&tx, start, now).is_empty());
    }

    #[test]
    fn a_one_shot_waits_for_its_time_and_a_fire_ends_it() {
        let start = &stamp("2026-11-18T20:00:00Z");
        let now = at("2026-11-19T01:03:00Z");
        let due = at("2026-11-19T04:33:00Z");
        let r = format!(r#"{{"nextFireAt":{}000}}"#, due as i64);
        let tx = result(
            "2026-11-18T22:00:00.5Z",
            "Scheduled one-shot task a31852b4 (x). Session-only.",
            &r,
        );
        assert_eq!(
            pending_wakes(&tx, start, now),
            vec![format!("once\ta31852b4\t{}", due as i64)]
        );
        assert!(pending_wakes(&tx, start, due + 1.0).is_empty());
        let fire = r#"{"type":"system","subtype":"scheduled_task_fire","timestamp":"2026-11-19T00:00:00Z","taskId":"a31852b4"}"#;
        assert!(pending_wakes(&format!("{tx}\n{fire}"), start, now).is_empty());
    }

    #[test]
    fn a_wakeup_waits_its_clamped_delay_and_a_monitor_until_its_end() {
        let start = &stamp("2026-11-20T10:00:00Z");
        let now = at("2026-11-20T12:30:00Z");
        let wake = r#"{"type":"assistant","timestamp":"2026-11-20T12:20:00Z","message":{"content":[{"type":"tool_use","id":"w","name":"ScheduleWakeup","input":{"delaySeconds":99999}}]}}"#;
        let due = at("2026-11-20T13:20:00Z") as i64;
        assert_eq!(
            pending_wakes(wake, start, now),
            vec![format!("wakeup\t-\t{due}")]
        );
        let mon = result(
            "2026-11-20T12:20:00Z",
            "Monitor started (task blf2, expires in 30m).",
            r#"{"timeoutMs":1800000}"#,
        );
        let end = at("2026-11-20T12:50:00Z") as i64;
        assert_eq!(
            pending_wakes(&mon, start, now),
            vec![format!("monitor\tblf2\t{end}")]
        );
        let notice = r#"{"type":"queue-operation","content":"<task-id>blf2</task-id>\n<status>completed</status>"}"#;
        assert!(pending_wakes(&format!("{notice}\n{mon}"), start, now).is_empty());
        let stop = result(
            "2026-11-20T12:21:00Z",
            r#"{"message":"Successfully stopped task: blf2 (x)"}"#,
            "{}",
        );
        assert!(pending_wakes(&format!("{mon}\n{stop}"), start, now).is_empty());
    }

    #[test]
    fn wake_phrase_names_the_soonest_and_counts_the_rest() {
        assert_eq!(
            wake_phrase("cron\tb7b7\t-\n").as_deref(),
            Some("a recurring cron b7b7")
        );
        assert_eq!(
            wake_phrase("cron\tb7b7\t-\nmonitor\tm1\t-\n").as_deref(),
            Some("a recurring cron b7b7, +1 more")
        );
        assert_eq!(
            wake_phrase("monitor\tm1\t-\n").as_deref(),
            Some("a Monitor m1")
        );
        assert_eq!(wake_phrase(""), None);
    }

    #[test]
    fn wake_facts_says_cron_only_for_an_idle_plan_with_an_open_phase() {
        let tx = result(
            "2026-11-15T10:00:00Z",
            "Scheduled recurring job b7b7b7b7 (x). Session-only.",
            "{}",
        );
        let (start, now) = (&stamp("2026-11-15T00:00:00Z"), at("2026-11-15T12:00:00Z"));
        let plan = |idle, pq| Plan {
            idle,
            phases: "1/3",
            done: "1",
            total: "3",
            pq,
        };
        assert_eq!(
            wake_facts(&tx, start, now, 20, &plan("30", "-")),
            "a recurring cron b7b7b7b7\tyes"
        );
        assert_eq!(
            wake_facts(&tx, start, now, 20, &plan("0", "-")),
            "a recurring cron b7b7b7b7\t-"
        );
        assert_eq!(
            wake_facts(&tx, start, now, 20, &plan("30", "queued:x")),
            "a recurring cron b7b7b7b7\t-"
        );
        assert_eq!(wake_facts("", start, now, 20, &plan("30", "-")), "-\t-");
        // ar-3598: no plan, or a finished one, leaves the wake alone
        let none = Plan {
            phases: "-",
            done: "-",
            total: "-",
            ..plan("30", "-")
        };
        assert_eq!(
            wake_facts(&tx, start, now, 20, &none),
            "a recurring cron b7b7b7b7\t-"
        );
        let finished = Plan {
            phases: "3/3",
            done: "3",
            ..plan("30", "-")
        };
        assert_eq!(
            wake_facts(&tx, start, now, 20, &finished),
            "a recurring cron b7b7b7b7\t-"
        );
    }
}
