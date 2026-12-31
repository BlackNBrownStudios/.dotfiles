//! `fleet-bench guards [--days N] [--json]`: each guard's denials over the last N days (30), read from
//! the one denial record every Claude and Codex hook appends to (`hooklib.py` `record_denial`, BENCH_DENIALS):
//! denials, the sessions they fell in, and the last one. `since` is the record's first line, so a
//! reader can tell a quiet guard from a record too young to say. A missing record reads as none.

use super::{conf, io};
use fleet_base::clock;
use fleet_base::json::{self, Value};
use std::ops::ControlFlow;
use std::path::Path;

const USAGE: &str = "usage: fleet-bench guards [--days N] [--json]";

/// One guard's count over the window.
#[derive(Debug, Default, PartialEq)]
struct Count {
    guard: String,
    denials: usize,
    sessions: Vec<String>,
    last: i64,
}

/// The record's first line's time (none when empty) and each guard's count since `from`, most
/// denials first, then by name. A line that is not a denial (no ts or guard) is skipped.
fn tally(lines: &[String], from: i64) -> (Option<i64>, Vec<Count>) {
    let mut first = None;
    let mut out: Vec<Count> = Vec::new();
    for l in lines {
        let Some(v) = json::parse(l) else { continue };
        let (Some(ts), Some(guard)) = (v.at("ts").as_f64(), v.at("guard").as_str()) else {
            continue;
        };
        let ts = ts as i64;
        first = Some(first.map_or(ts, |f: i64| f.min(ts)));
        if ts < from || guard.is_empty() {
            continue;
        }
        let i = match out.iter().position(|c| c.guard == guard) {
            Some(i) => i,
            None => {
                out.push(Count {
                    guard: guard.into(),
                    ..Count::default()
                });
                out.len() - 1
            }
        };
        let c = &mut out[i];
        c.denials += 1;
        c.last = c.last.max(ts);
        let sid = v.str_at("session");
        if !sid.is_empty() && !c.sessions.iter().any(|s| s == sid) {
            c.sessions.push(sid.into());
        }
    }
    out.sort_by(|a, b| {
        b.denials
            .cmp(&a.denials)
            .then_with(|| a.guard.cmp(&b.guard))
    });
    (first, out)
}

fn as_json(days: i64, first: Option<i64>, counts: &[Count]) -> String {
    let rows = counts
        .iter()
        .map(|c| {
            Value::obj(vec![
                ("guard", Value::Str(c.guard.clone())),
                ("denials", Value::Num(c.denials as f64)),
                ("sessions", Value::Num(c.sessions.len() as f64)),
                ("last", Value::Num(c.last as f64)),
            ])
        })
        .collect();
    let since = first.map_or(Value::Null, |t| Value::Num(t as f64));
    Value::obj(vec![
        ("days", Value::Num(days as f64)),
        ("since", since),
        ("guards", Value::Arr(rows)),
    ])
    .to_json()
        + "\n"
}

fn as_text(days: i64, first: Option<i64>, counts: &[Count]) -> String {
    let since = first.map_or_else(|| "never".into(), clock::local_minute);
    let mut t = format!("guard denials over {days} days (record since {since})\n");
    if counts.is_empty() {
        t.push_str("  none\n");
    }
    for c in counts {
        t.push_str(&format!(
            "  {:>8} {:>8}  {}  {}\n",
            c.denials,
            c.sessions.len(),
            clock::local_minute(c.last),
            c.guard
        ));
    }
    t
}

/// The record's lines, none when it does not exist; an unreadable record is the error.
fn read(p: &Path) -> Result<Vec<String>, String> {
    if !p.exists() {
        return Ok(Vec::new());
    }
    let mut lines = Vec::new();
    fleet_base::jsonl::lines(p, |l| {
        lines.push(l.to_string());
        ControlFlow::Continue(())
    })?;
    Ok(lines)
}

pub(super) fn verb(args: &[String]) -> i32 {
    let (mut days, mut as_j) = (30, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => as_j = true,
            "--days" => match it
                .next()
                .and_then(|n| n.parse::<i64>().ok())
                .filter(|n| *n > 0)
            {
                Some(n) => days = n,
                None => {
                    io::say("guards: --days is a whole number of days");
                    return 2;
                }
            },
            _ => {
                io::say(USAGE);
                return 2;
            }
        }
    }
    let path = conf::get("BENCH_DENIALS");
    let lines = match read(Path::new(&path)) {
        Ok(l) => l,
        Err(e) => {
            io::say(&e);
            return 1;
        }
    };
    let (first, counts) = tally(&lines, io::now() - days * 86_400);
    io::out(&if as_j {
        as_json(days, first, &counts)
    } else {
        as_text(days, first, &counts)
    });
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(r: &[&str]) -> Vec<String> {
        r.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn counts_each_guard_in_the_window_most_first() {
        let lines = rows(&[
            r#"{"ts":100,"guard":"block-poll","session":"a","tool":"Bash"}"#,
            r#"{"ts":200,"guard":"forge-guard","session":"a","tool":"Bash"}"#,
            r#"{"ts":300,"guard":"block-poll","session":"b","tool":"Read"}"#,
            r#"{"ts":400,"guard":"block-poll","session":"b","tool":"Bash"}"#,
            "not json",
            r#"{"ts":500,"session":"c"}"#,
        ]);
        let (first, c) = tally(&lines, 150);
        assert_eq!(first, Some(100));
        assert_eq!(c.len(), 2);
        assert_eq!(
            (
                c[0].guard.as_str(),
                c[0].denials,
                c[0].sessions.len(),
                c[0].last
            ),
            ("block-poll", 2, 1, 400)
        );
        assert_eq!(
            (c[1].guard.as_str(), c[1].denials, c[1].last),
            ("forge-guard", 1, 200)
        );
        let j = json::parse(&as_json(30, first, &c)).unwrap();
        assert_eq!(j.at("since").as_f64(), Some(100.0));
        assert_eq!(j.at("guards").items()[0].str_at("guard"), "block-poll");
    }

    #[test]
    fn an_empty_record_reads_as_no_denials_since_never() {
        let (first, c) = tally(&[], 0);
        assert_eq!((first, c.len()), (None, 0));
        assert!(as_text(30, first, &c).contains("since never"));
        assert!(as_json(30, first, &c).contains(r#""since":null"#));
    }

    /// The writer and this reader name one file: hooklib.py's path is BENCH_DENIALS's default.
    #[test]
    fn the_default_is_the_file_hooklib_writes() {
        let d = conf::OWN_DEFAULTS
            .iter()
            .find(|(k, _)| *k == "BENCH_DENIALS")
            .unwrap()
            .1;
        assert_eq!(
            d,
            "${XDG_STATE_HOME:-$HOME/.local/state}/guards/denials.jsonl"
        );
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../.claude/hooks/hooklib.py");
        let hook = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        assert!(hook.contains(r#"os.path.join(state, "guards", "denials.jsonl")"#));
        assert!(hook.contains(r#"os.environ.get("XDG_STATE_HOME")"#));
    }
}
