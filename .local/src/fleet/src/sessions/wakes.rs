//! fleet-sessions' read of what will wake a session by itself, from its transcript: a recurring or
//! one-shot cron (CronCreate), the last ScheduleWakeup, or an armed Monitor. Each lives only in the
//! Claude process that made it, so a job made before the known start of that process is gone, while
//! a durable cron outlives it. The transcript is the only record: a session-only job is never
//! written to disk and no event names it. Only the lines naming one are parsed (7 ms on a 43 MB
//! transcript, so no cache); api-request lines repeat the conversation and are skipped. 2026-11-19:
//! d4b20268 waited on its 04:33 sprint-cut cron and was closed at 01:03 as quiet (ar-3598).

use super::facts::lines;
use crate::clock;
use crate::json::{self, Value};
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

    /// common.bash cron_line: a tool_result of `c` with no toolUseResult.
    fn cron(ts: &str, c: &str) -> String {
        format!(
            r#"{{"type":"user","timestamp":"{ts}","message":{{"content":[{{"type":"tool_result","tool_use_id":"t","content":{}}}]}}}}"#,
            json::quote(c)
        ) + "\n"
    }

    /// common.bash fire_line: the "Running scheduled task" row of job `id`.
    fn fire(ts: &str, id: &str) -> String {
        format!(
            r#"{{"type":"system","subtype":"scheduled_task_fire","content":"Running scheduled task (Nov 16 9:36am)","timestamp":"{ts}","taskId":"{id}"}}"#
        ) + "\n"
    }

    /// common.bash wakeup_line: a ScheduleWakeup call with input `i`.
    fn wakeup(ts: &str, i: &str) -> String {
        format!(
            r#"{{"type":"assistant","timestamp":"{ts}","message":{{"content":[{{"type":"tool_use","id":"w","name":"ScheduleWakeup","input":{i}}}]}}}}"#
        ) + "\n"
    }

    /// common.bash notice_line: a Monitor's task notification with `status`.
    fn notice(ts: &str, id: &str, status: &str) -> String {
        format!(
            r#"{{"type":"queue-operation","operation":"enqueue","timestamp":"{ts}","content":"<task-notification>\n<task-id>{id}</task-id>\n<tool-use-id>t</tool-use-id>\n<status>{status}</status>\n<summary>Monitor \"x\" stream ended</summary>\n</task-notification>"}}"#
        ) + "\n"
    }

    fn has_cron(w: &[String]) -> bool {
        w.iter().any(|l| l.starts_with("cron\t"))
    }

    // A phase a live cron of the session runs is the session's own, in place (ar-2449: the
    // coordinator hub/dotfiles:1 read LANDED "P3 land today" and drew a wind-down nudge while its
    // hourly cron ran P3).
    #[test]
    fn pending_wakes_cron_a_recurring_job_is_live_until_cancelled_after_the_claude_start_and_under_7_days_old(
    ) {
        let (start, now) = (&stamp("2026-11-14T00:00:00Z"), at("2026-11-16T12:00:00Z"));
        // prose, not a result
        let mut t = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Scheduled recurring job zzzz"}]}}"#.to_string() + "\n";
        t += &cron("2026-11-15T10:00:00.123Z", "Scheduled recurring job a6a8114f (Every hour at :17). Next run: Nov 15 11:17am. Session-only.");
        assert!(has_cron(&pending_wakes(&t, start, now)));
        // a one-shot is not in-place work
        let o = cron(
            "2026-11-15T10:00:00Z",
            "Scheduled one-shot task f0f8a782 (43 9 13 11 *). Next run: Nov 13 9:43am.",
        );
        assert!(!has_cron(&pending_wakes(&o, start, now)));
        t += &cron("2026-11-15T20:00:00Z", "Cancelled job a6a8114f.");
        assert!(!has_cron(&pending_wakes(&t, start, now)));
        // a second job keeps it live, a cancel of the first notwithstanding
        t += &cron(
            "2026-11-15T21:00:00Z",
            "Scheduled recurring job b7b7b7b7 (7,27,47 * * * *). Next run: x. Session-only.",
        );
        assert!(has_cron(&pending_wakes(&t, start, now)));
        // made before this claude started: the process that held it is gone
        assert!(!has_cron(&pending_wakes(
            &t,
            &stamp("2026-11-15T22:00:00Z"),
            now
        )));
        // past the 7-day expiry
        assert!(!has_cron(&pending_wakes(
            &t,
            start,
            at("2026-11-23T00:00:00Z")
        )));
        // no transcript, no cron
        assert!(pending_wakes("", start, now).is_empty());
    }

    #[test]
    fn pending_wakes_cron_a_durable_job_survives_a_resume_an_unknown_claude_start_counts_no_session_only_job(
    ) {
        let (start, now) = (&stamp("2026-11-16T00:00:00Z"), at("2026-11-16T12:00:00Z"));
        let durable = cron(
            "2026-11-15T10:00:00Z",
            "Scheduled recurring job c1c1c1c1 (Every hour at :17). Next run: x. Written to disk.",
        );
        assert!(has_cron(&pending_wakes(&durable, start, now)));
        let session = "Scheduled recurring job d2d2d2d2 (Every hour at :17). Next run: x. Session-only (not written to disk, dies when Claude exits).";
        let before = cron("2026-11-15T10:00:00Z", session);
        assert!(!has_cron(&pending_wakes(&before, start, now)));
        assert!(!has_cron(&pending_wakes(&before, "-", now)));
        let after = cron("2026-11-16T10:00:00Z", session);
        assert!(has_cron(&pending_wakes(&after, start, now)));
    }

    #[test]
    fn pending_wakes_cron_a_session_only_job_that_fires_after_the_claude_start_is_live_one_that_fired_only_before_is_not(
    ) {
        // ar-2604: a session-only job a --resume carried over keeps firing (hub/dotfiles:1)
        let (start, now) = (&stamp("2026-11-16T17:18:00Z"), at("2026-11-17T12:00:00Z"));
        let job = |text: &str| cron("2026-11-13T10:00:00Z", text);
        let long = "Scheduled recurring job a6a8114f (Every hour at :17). Next run: x. Session-only (not written to disk, dies when Claude exits).";
        let mut t = job(long) + &fire("2026-11-16T10:36:32.100Z", "a6a8114f");
        assert!(!has_cron(&pending_wakes(&t, start, now)));
        t += &fire("2026-11-16T17:36:32.100Z", "a6a8114f");
        assert!(has_cron(&pending_wakes(&t, start, now)));
        // an unknown claude start still counts no session-only job, fired or not
        assert!(!has_cron(&pending_wakes(&t, "-", now)));
        // a fire of another id does not revive it, and a cancel after the fire ends it
        let short =
            "Scheduled recurring job a6a8114f (Every hour at :17). Next run: x. Session-only.";
        let other = job(short) + &fire("2026-11-16T17:36:00Z", "ffffffff");
        assert!(!has_cron(&pending_wakes(&other, start, now)));
        let fired = job(short) + &fire("2026-11-16T17:36:00Z", "a6a8114f");
        let cancelled = fired.clone() + &cron("2026-11-16T18:00:00Z", "Cancelled job a6a8114f.");
        assert!(!has_cron(&pending_wakes(&cancelled, start, now)));
        // past the 7-day expiry of the job, fires or not
        assert!(!has_cron(&pending_wakes(
            &fired,
            start,
            at("2026-11-21T00:00:00Z")
        )));
    }

    #[test]
    fn pending_wakes_a_one_shot_cron_waits_until_it_fires_is_cancelled_or_its_time_passes() {
        // ar-3598
        let (start, now) = (&stamp("2026-11-18T20:00:00Z"), at("2026-11-19T01:03:00Z"));
        let due = at("2026-11-19T04:33:00Z") as i64;
        let t = result(
            "2026-11-18T22:00:00.5Z",
            "Scheduled one-shot task a31852b4 (33 4 19 11 *). Next run: Nov 19 4:33am. Session-only (not written to disk, dies when Claude exits). It will fire once then auto-delete.",
            &format!(r#"{{"id":"a31852b4","recurring":false,"durable":false,"nextFireAt":{due}000}}"#),
        ) + "\n";
        // a one-shot is no recurring cron
        assert_eq!(
            pending_wakes(&t, start, now),
            vec![format!("once\ta31852b4\t{due}")]
        );
        // past its time, made before this claude started (session-only), fired or cancelled: nothing
        assert!(pending_wakes(&t, start, due as f64 + 1.0).is_empty());
        assert!(pending_wakes(&t, &stamp("2026-11-18T23:00:00Z"), now).is_empty());
        assert!(pending_wakes(&t, "-", now).is_empty());
        let fired = t.clone() + &fire("2026-11-19T00:00:00Z", "a31852b4");
        assert!(pending_wakes(&fired, start, now).is_empty());
        let cancelled = t.clone() + &cron("2026-11-19T00:00:00Z", "Cancelled job a31852b4.");
        assert!(pending_wakes(&cancelled, start, now).is_empty());
        // a recurring job reads as cron, beside the one-shot, the one with a known time first
        let both = t + &cron(
            "2026-11-18T22:10:00Z",
            "Scheduled recurring job b7b7b7b7 (7,27,47 * * * *). Next run: x. Session-only.",
        );
        assert_eq!(
            pending_wakes(&both, start, now),
            vec![
                format!("once\ta31852b4\t{due}"),
                "cron\tb7b7b7b7\t-".to_string()
            ]
        );
    }

    #[test]
    fn pending_wakes_the_last_schedule_wakeup_waits_its_delay_a_stop_ends_it() {
        // ar-3598
        let (start, now) = (&stamp("2026-11-20T10:00:00Z"), at("2026-11-20T12:30:00Z"));
        let wake = |iso: &str| vec![format!("wakeup\t-\t{}", at(iso) as i64)];
        let mut t = wakeup(
            "2026-11-20T11:00:00Z",
            r#"{"delaySeconds": 600, "prompt": "p"}"#,
        ) + &wakeup(
            "2026-11-20T12:10:00Z",
            r#"{"delaySeconds": 1800, "prompt": "p"}"#,
        );
        assert_eq!(pending_wakes(&t, start, now), wake("2026-11-20T12:40:00Z"));
        // the runtime clamps the delay to 3600s
        let long = wakeup(
            "2026-11-20T12:20:00Z",
            r#"{"delaySeconds": 99999, "prompt": "p"}"#,
        );
        assert_eq!(
            pending_wakes(&long, start, now),
            wake("2026-11-20T13:20:00Z")
        );
        t += &wakeup("2026-11-20T12:20:00Z", r#"{"stop": true}"#);
        assert!(pending_wakes(&t, start, now).is_empty());
        // one already due, or one an earlier claude set, is nothing
        let due = wakeup("2026-11-20T11:00:00Z", r#"{"delaySeconds": 600}"#);
        assert!(pending_wakes(&due, start, now).is_empty());
        assert!(pending_wakes(&long, &stamp("2026-11-20T12:25:00Z"), now).is_empty());
        // the ScheduleWakeup schema an api-request line carries is no call
        let blob = r#"{"type":"api-request-blob","tools":[{"name":"ScheduleWakeup","input":{"delaySeconds":600}}]}"#;
        assert!(pending_wakes(blob, start, now).is_empty());
    }

    #[test]
    fn pending_wakes_an_armed_monitor_waits_until_it_expires_or_a_notice_or_task_stop_ends_it() {
        // ar-3598, ar-4158
        let (start, now) = (&stamp("2026-11-20T10:00:00Z"), at("2026-11-20T12:10:00Z"));
        let armed = |w: &[String]| w.iter().any(|l| l.starts_with("monitor\tblf2qpuvu"));
        let t = result(
            "2026-11-20T12:00:00Z",
            "Monitor started (task blf2qpuvu, expires in 30m unless the source ends first).",
            r#"{"taskId":"blf2qpuvu","timeoutMs":1800000,"persistent":false}"#,
        ) + "\n";
        assert_eq!(
            pending_wakes(&t, start, now),
            vec![format!(
                "monitor\tblf2qpuvu\t{}",
                at("2026-11-20T12:30:00Z") as i64
            )]
        );
        assert!(pending_wakes(&t, start, at("2026-11-20T12:31:00Z")).is_empty());
        // a running notice is an event, not the end; a completed one, or another task's, as named
        let mut r = t.clone()
            + &notice("2026-11-20T12:05:00Z", "blf2qpuvu", "running")
            + &notice("2026-11-20T12:05:00Z", "other", "completed");
        assert!(armed(&pending_wakes(&r, start, now)));
        r += &notice("2026-11-20T12:06:00Z", "blf2qpuvu", "completed");
        assert!(pending_wakes(&r, start, now).is_empty());
        // Claude Code can write the end notice before the "Monitor started" line (a source that ends at once)
        let early = notice("2026-11-20T12:00:00.725Z", "blf2qpuvu", "completed") + &t;
        assert!(pending_wakes(&early, start, now).is_empty());
        // a TaskStop result ends it with no notification: the JSON tool_result Claude Code writes, or
        // the bare text; a stop of another task, or the words inside some other output, do not
        let mut s = t.clone()
            + &result(
                "2026-11-20T12:03:00Z",
                r#"{"message":"Successfully stopped task: other (sleep 9)","task_id":"other"}"#,
                r#"{"task_id":"other"}"#,
            )
            + "\n"
            + &result(
                "2026-11-20T12:03:30Z",
                "grep says: Successfully stopped task: blf2qpuvu",
                "{}",
            )
            + "\n";
        assert!(armed(&pending_wakes(&s, start, now)));
        s += &result(
            "2026-11-20T12:04:00Z",
            r#"{"message":"Successfully stopped task: blf2qpuvu (tail -f x)","task_id":"blf2qpuvu"}"#,
            r#"{"task_id":"blf2qpuvu"}"#,
        );
        assert!(pending_wakes(&s, start, now).is_empty());
        let bare = t + &result(
            "2026-11-20T12:04:00Z",
            "Successfully stopped task: blf2qpuvu",
            "{}",
        );
        assert!(pending_wakes(&bare, start, now).is_empty());
    }

    #[test]
    fn pending_wakes_a_persistent_monitor_holds_7_days_as_a_recurring_cron_does() {
        // ar-3598: a persistent Monitor has no expiry
        let start = &stamp("2026-11-20T10:00:00Z");
        let mut p = result(
            "2026-11-20T12:00:00Z",
            "Monitor started (task p1p1p1p1, persistent).",
            r#"{"taskId":"p1p1p1p1","timeoutMs":1800000,"persistent":true}"#,
        ) + "\n";
        let held = vec!["monitor\tp1p1p1p1\t-".to_string()];
        assert_eq!(pending_wakes(&p, start, at("2026-11-20T18:00:00Z")), held);
        assert!(pending_wakes(&p, start, at("2026-11-27T13:00:00Z")).is_empty());
        // a fire row with no taskId is skipped, not an error that blanks every wake
        p += r#"{"type":"system","subtype":"scheduled_task_fire","timestamp":"2026-11-20T12:30:00Z"}"#;
        assert_eq!(pending_wakes(&p, start, at("2026-11-20T18:00:00Z")), held);
    }

    #[test]
    fn wake_phrase_names_the_soonest_wake_in_words_and_counts_the_rest() {
        // ar-3598; the time in the local zone, by clock.rs local_hm_names_the_weekday_and_the_minute
        let t = at("2026-11-19T04:33:00Z") as i64;
        let hm = clock::local_hm(t);
        let phrase = |w: String| wake_phrase(&w);
        assert_eq!(
            phrase(format!("once\ta318\t{t}\ncron\tb7b7\t-\n")),
            Some(format!("a one-shot cron a318 at {hm}, +1 more"))
        );
        assert_eq!(
            phrase(format!("monitor\tm1\t{t}\n")),
            Some(format!("a Monitor m1 until {hm}"))
        );
        assert_eq!(
            phrase(format!("wakeup\t-\t{t}\n")),
            Some(format!("a ScheduleWakeup at {hm}"))
        );
    }
}
