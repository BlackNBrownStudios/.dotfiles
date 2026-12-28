//! `agent-usage wakes [--since 24h] [--project SUBSTR] [--json]`: API calls per wake-up. Every Claude
//! Code API call re-reads the session's whole context (~150k tokens at the cache-read price), so how
//! many calls a wake takes drives the cost.
//!
//! A wake is a `user` entry that is not a tool_result and not a bare `<system-reminder>` or skill
//! injection. Its trigger: `<task-notification>` -> background-task; "Another Claude session sent a
//! message" -> peer-message; a compaction summary (isCompactSummary) -> compaction;
//! `<command-message>NAME` -> command:NAME; "Stop hook" -> stop-hook; anything else -> human.
//! A background-task wake also gets a verdict from the first tool_result after it: pass, fail or
//! other. Calls are the distinct assistant message ids up to the next wake; only wakes stamped inside
//! the window count. Reads the main transcripts (`<projects>/*/*.jsonl`) modified in the window;
//! subagent transcripts (subdirectories) are NOT read, they are other threads.

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use super::burn_scan::without_reminders;
use crate::ere::Ere;
use crate::json::{self, Value};

const USAGE: &str = "wakes [--since 24h] [--project SUBSTR] [--json]";
const FAIL: &str =
    "FAIL|(^|[^0-9])[1-9][0-9]* failed|(exit(ed)?|rc)[ =:]*(with )?(code )?[ =:]*[1-9]";
const PASS: &str =
    "passed, 0 failed|(exit(ed)?|rc)[ =:]*(with )?(code )?[ =:]*0([^0-9]|$)|green";

/// One wake: what woke the agent, a background task's verdict, its calls and their cache reads.
#[derive(Debug, PartialEq)]
struct Wake {
    trigger: String,
    verdict: Option<String>,
    calls: f64,
    cache_read: f64,
}

/// `--since`: digits with one of s, m, h, d (none is seconds), in seconds.
fn seconds(since: &str) -> Option<i64> {
    let (n, unit) = match since.char_indices().last() {
        Some((i, c)) if "smhd".contains(c) => (&since[..i], c),
        _ => (since, 's'),
    };
    if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: i64 = n.parse().ok()?;
    n.checked_mul(match unit {
        'm' => 60,
        'h' => 3600,
        'd' => 86400,
        _ => 1,
    })
}

/// A message's text: a string content as is, an array's text blocks joined.
fn text(d: &Value) -> String {
    match d.at("message").at("content") {
        Value::Str(s) => s.clone(),
        Value::Arr(a) => a
            .iter()
            .filter(|b| b.at("type").as_str() == Some("text"))
            .map(|b| b.at("text").as_str().unwrap_or(""))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// The tool results' text, joined.
fn result_text(d: &Value) -> String {
    d.at("message")
        .at("content")
        .items()
        .iter()
        .filter(|b| b.at("type").as_str() == Some("tool_result"))
        .map(|b| match b.at("content") {
            Value::Str(s) => s.clone(),
            Value::Arr(a) => a
                .iter()
                .map(|x| x.at("text").as_str().unwrap_or(""))
                .collect::<Vec<_>>()
                .join("\n"),
            _ => String::new(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The name in the first `<command-message>NAME` with a name.
fn command(t: &str) -> Option<&str> {
    const TAG: &str = "<command-message>";
    t.match_indices(TAG).find_map(|(i, _)| {
        let rest = &t[i + TAG.len()..];
        let name = &rest[..rest.find('<').unwrap_or(rest.len())];
        (!name.is_empty()).then_some(name)
    })
}

fn trigger(d: &Value, t: &str) -> String {
    let lead = t.strip_prefix('\n').unwrap_or(t);
    if t.contains("<task-notification>") {
        "background-task".into()
    } else if lead.starts_with("Another Claude session sent a message") {
        "peer-message".into()
    } else if d.at("isCompactSummary").truthy() {
        "compaction".into()
    } else if let Some(name) = command(t) {
        format!("command:{name}")
    } else if lead.starts_with("Stop hook") {
        "stop-hook".into()
    } else {
        "human".into()
    }
}

struct Verdicts {
    fail: Ere,
    pass: Ere,
}

impl Verdicts {
    fn new() -> Self {
        Self {
            fail: Ere::new(FAIL),
            pass: Ere::new(PASS),
        }
    }
    fn of(&self, t: &str) -> &'static str {
        if self.fail.hit(t.as_bytes()) {
            "fail"
        } else if self.pass.hit(t.as_bytes()) {
            "pass"
        } else {
            "other"
        }
    }
}

/// The wakes one transcript stamped at or after `since` (a UTC `...T..:..:...000Z` stamp, compared
/// as a string as the transcripts write theirs).
fn wakes<R: BufRead>(lines: R, since: &str, verdicts: &Verdicts, out: &mut Vec<Wake>) {
    let mut open: Option<Wake> = None;
    let mut seen = BTreeSet::new();
    let mut close = |open: &mut Option<Wake>, seen: &mut BTreeSet<String>| {
        if let Some(mut w) = open.take() {
            if w.trigger == "background-task" && w.verdict.is_none() {
                w.verdict = Some("other".into());
            }
            out.push(w);
        }
        seen.clear();
    };
    for line in lines.split(b'\n').map_while(Result::ok) {
        let Some(d) = json::parse(&String::from_utf8_lossy(&line)) else {
            continue;
        };
        let kind = d.at("type").as_str().unwrap_or("");
        if !matches!(kind, "user" | "assistant") || d.at("isSidechain") == &Value::Bool(true) {
            continue;
        }
        if kind == "assistant" {
            let id = d.at("message").at("id");
            if id == &Value::Null {
                continue;
            }
            if let Some(w) = open.as_mut() {
                if seen.insert(id.text()) {
                    w.calls += 1.0;
                    w.cache_read += d
                        .at("message")
                        .at("usage")
                        .at("cache_read_input_tokens")
                        .as_f64()
                        .unwrap_or(0.0);
                }
            }
            continue;
        }
        let content = d.at("message").at("content");
        if content
            .items()
            .iter()
            .any(|b| b.at("type").as_str() == Some("tool_result"))
        {
            if let Some(w) = open.as_mut() {
                if w.trigger == "background-task" && w.verdict.is_none() {
                    w.verdict = Some(verdicts.of(&result_text(&d)).into());
                }
            }
            continue;
        }
        let t = text(&d);
        if without_reminders(&t).trim().is_empty()
            || t.strip_prefix('\n')
                .unwrap_or(&t)
                .starts_with("Base directory for this skill")
        {
            continue;
        }
        close(&mut open, &mut seen);
        if d.at("timestamp").as_str().is_some_and(|s| s >= since) {
            let trigger = trigger(&d, &t);
            open = Some(Wake {
                verdict: None,
                trigger,
                calls: 0.0,
                cache_read: 0.0,
            });
        }
    }
    close(&mut open, &mut seen);
}

/// The main transcripts under `root` modified after `start`, in a project dir whose name holds
/// `project`, in byte order.
fn transcripts(root: &Path, start: i64, project: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for dir in std::fs::read_dir(root).into_iter().flatten().flatten() {
        if !dir.file_name().to_string_lossy().contains(project) {
            continue;
        }
        for f in std::fs::read_dir(dir.path()).into_iter().flatten().flatten() {
            let p = f.path();
            let newer = f
                .metadata()
                .ok()
                .filter(|m| m.is_file())
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .is_some_and(|d| d.as_secs_f64() > start as f64);
            if newer && p.extension().is_some_and(|e| e == "jsonl") {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

fn median(c: &[f64]) -> Value {
    let n = c.len();
    match n {
        0 => Value::Null,
        _ if n % 2 == 1 => Value::Num(c[(n - 1) / 2]),
        _ => Value::Num((c[n / 2 - 1] + c[n / 2]) / 2.0),
    }
}

fn stat(w: &[&Wake]) -> Vec<(&'static str, Value)> {
    let mut c: Vec<f64> = w.iter().map(|w| w.calls).collect();
    c.sort_by(f64::total_cmp);
    let p90 = match (c.len() as f64 * 0.9).ceil() as usize {
        0 => Value::Null,
        k => Value::Num(c[k - 1]),
    };
    let cache = w.iter().fold(0.0, |a, w| a + w.cache_read);
    vec![
        ("wakes", json::count(w.len())),
        ("calls", Value::Num(c.iter().fold(0.0, |a, b| a + b))),
        ("median", median(&c)),
        ("p90", p90),
        ("cache_read_m", Value::Num((cache / 10000.0).round() / 100.0)),
    ]
}

fn verdict(v: &Option<String>) -> Value {
    v.as_deref().map_or(Value::Null, json::text)
}

/// The report: one row per trigger and verdict, the most calls first, and every wake together.
fn report(since: &str, files: usize, w: &[Wake]) -> Value {
    let groups = json::group_by(w.iter().collect(), |w: &&Wake| {
        Value::Arr(vec![json::text(&w.trigger), verdict(&w.verdict)])
    });
    let rows: Vec<Value> = groups
        .iter()
        .map(|g| {
            let mut row = vec![
                ("trigger", json::text(&g[0].trigger)),
                ("verdict", verdict(&g[0].verdict)),
            ];
            row.extend(stat(g));
            Value::obj(row)
        })
        .collect();
    let rows = json::sort_by(rows, |r| Value::Num(-r.at("calls").f()));
    Value::obj(vec![
        ("since", json::text(since)),
        ("files", json::count(files)),
        ("rows", Value::Arr(rows)),
        ("all", Value::obj(stat(&w.iter().collect::<Vec<_>>()))),
    ])
}

fn render(r: &Value) -> String {
    let mut table = vec![[
        "trigger",
        "verdict",
        "wakes",
        "calls",
        "median",
        "p90",
        "cache_read_M",
    ]
    .map(String::from)
    .to_vec()];
    let mut all = r.at("all").clone();
    all.put("trigger", json::text("all"));
    for row in r.at("rows").items().iter().chain([&all]) {
        table.push(
            [
                "trigger",
                "verdict",
                "wakes",
                "calls",
                "median",
                "p90",
                "cache_read_m",
            ]
            .iter()
            .map(|k| json::or_dash(row.at(k)))
            .collect(),
        );
    }
    let mut out = format!(
        "wakes in the last {} ({} transcripts; subagent transcripts not read)\n\n",
        r.at("since").text(),
        r.at("files").text()
    );
    for line in crate::columns::aligned(&table) {
        out.push_str(&line);
        out.push('\n');
    }
    out
}

pub fn run(args: &[String]) -> i32 {
    let usage = || super::usage(USAGE);
    let Ok(a) = super::args(args, &["--since", "--project"], &["--json"]) else {
        return usage();
    };
    if !a.what.is_empty() {
        return usage();
    }
    let since = a.value("--since", "24h");
    let Some(secs) = seconds(since) else {
        eprintln!("agent-usage: bad --since '{since}' (use 90m, 24h, 7d)");
        return 2;
    };
    let start = crate::clock::now() - secs;
    let iso = format!("{}.000Z", crate::clock::utc_z(start).trim_end_matches('Z'));
    let files = transcripts(&super::projects_root(), start, a.value("--project", ""));
    let verdicts = Verdicts::new();
    let mut w = Vec::new();
    for f in &files {
        if let Ok(fh) = std::fs::File::open(f) {
            wakes(BufReader::new(fh), &iso, &verdicts, &mut w);
        }
    }
    let r = report(since, files.len(), &w);
    super::put(&if a.has("--json") {
        r.to_json() + "\n"
    } else {
        render(&r)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan(lines: &[&str], since: &str) -> Vec<Wake> {
        let mut out = Vec::new();
        wakes(lines.join("\n").as_bytes(), since, &Verdicts::new(), &mut out);
        out
    }

    const T: &str = "2026-01-01T00:00:00.000Z";

    fn user(content: &str) -> String {
        format!(r#"{{"type":"user","timestamp":"{T}","message":{{"content":{content}}}}}"#)
    }
    fn reply(id: &str, read: u32) -> String {
        format!(r#"{{"type":"assistant","message":{{"id":"{id}","usage":{{"cache_read_input_tokens":{read}}}}}}}"#)
    }

    #[test]
    fn since_takes_a_unit_or_none() {
        assert_eq!(seconds("90m"), Some(5400));
        assert_eq!(seconds("2d"), Some(172800));
        assert_eq!(seconds("45"), Some(45));
        for bad in ["soon", "", "h", "1.5h", "-1h"] {
            assert_eq!(seconds(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_background_wake_takes_the_first_result_and_counts_a_message_once() {
        let w = scan(
            &[
                &user(r#""<task-notification>done</task-notification>""#),
                &reply("m1", 1000),
                &reply("m1", 1000),
                &user(r#"[{"type":"tool_result","content":"3 passed, 0 failed"}]"#),
                &user(r#"[{"type":"tool_result","content":"FAIL"}]"#),
                &reply("m2", 500),
                &user(r#""<system-reminder>x</system-reminder>""#),
                &user(r#""Base directory for this skill: /x""#),
                &reply("m3", 0),
            ],
            T,
        );
        assert_eq!(
            w,
            vec![Wake {
                trigger: "background-task".into(),
                verdict: Some("pass".into()),
                calls: 3.0,
                cache_read: 1500.0,
            }]
        );
    }

    #[test]
    fn triggers_and_the_window() {
        let w = scan(
            &[
                &user(r#""Another Claude session sent a message""#),
                &user(r#""<command-message>one-shot</command-message>""#),
                &user(r#""\nStop hook feedback""#),
                &user(r#""<task-notification>x""#),
                &user(r#""hello""#),
            ],
            T,
        );
        let got: Vec<_> = w
            .iter()
            .map(|w| (w.trigger.as_str(), w.verdict.as_deref()))
            .collect();
        assert_eq!(
            got,
            vec![
                ("peer-message", None),
                ("command:one-shot", None),
                ("stop-hook", None),
                ("background-task", Some("other")),
                ("human", None),
            ]
        );
        // negative control: a window after every stamp counts nothing
        assert!(scan(&[&user(r#""hello""#), &reply("a", 1)], "2027").is_empty());
    }

    #[test]
    fn verdicts_read_exit_codes_and_counts() {
        let v = Verdicts::new();
        assert_eq!(v.of("exit code 0"), "pass");
        assert_eq!(v.of("rc=2"), "fail");
        assert_eq!(v.of("12 failed"), "fail");
        assert_eq!(v.of("all green"), "pass");
        assert_eq!(v.of("exit 10"), "fail");
        assert_eq!(v.of("nothing"), "other");
    }

    #[test]
    fn the_report_groups_and_ranks_by_calls() {
        let w = |t: &str, calls: f64| Wake {
            trigger: t.into(),
            verdict: None,
            calls,
            cache_read: 1e6,
        };
        let r = report("24h", 1, &[w("human", 1.0), w("human", 4.0), w("peer-message", 9.0)]);
        assert_eq!(
            r.at("rows").to_json(),
            r#"[{"trigger":"peer-message","verdict":null,"wakes":1,"calls":9,"median":9,"p90":9,"cache_read_m":1},{"trigger":"human","verdict":null,"wakes":2,"calls":5,"median":2.5,"p90":4,"cache_read_m":2}]"#
        );
        assert_eq!(
            r.at("all").to_json(),
            r#"{"wakes":3,"calls":14,"median":4,"p90":9,"cache_read_m":3}"#
        );
        let text = render(&r);
        let last: Vec<&str> = text.lines().last().unwrap().split_whitespace().collect();
        assert_eq!(last, ["all", "-", "3", "14", "4", "9", "3"]);
        assert!(text.starts_with("wakes in the last 24h (1 transcripts; subagent transcripts not read)\n\ntrigger"));
    }
}
