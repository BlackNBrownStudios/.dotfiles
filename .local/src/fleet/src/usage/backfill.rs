//! `agent-usage backfill`: telemetry filled into the registry rows that lack it.
//!
//! Two kinds of row can be repaired, which is what `--since` is for:
//! 1. One with no token data. The transcript fills it, and that never expires, so age is no matter.
//! 2. One whose cost is null because the register hook ran before OTel's 60s export. Only Prometheus
//!    has it, for a week. Past that a row with tokens is skipped: its transcript, which can reach
//!    hundreds of MB, would only give the same partial numbers again.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use agent_core::files::{flock_within, replace_private, with_suffix, Mode};

use super::session::Usage;
use fleet_base::json::{self, Value};
use crate::session_registry::file;

/// How far back a row's cost is still looked for: Prometheus's week and a day of slack.
const REPAIRABLE_S: i64 = 8 * 86_400; // mechanism: the metric store's retention plus a day

/// Seconds to wait for a registry another writer holds, as the register hook does.
const LOCK_S: u64 = 10; // mechanism: the register hook's own `flock -w 10`

/// The fields a fill sets.
const FIELDS: [&str; 6] = [
    "cost_usd",
    "usage_source",
    "usage_partial",
    "tokens",
    "models",
    "duration_s",
];

/// The session of a row worth filling, `None` for one that is complete or past repair.
fn wanting(r: &Value, since: i64) -> Option<String> {
    let id = r.at("session_id").as_str().filter(|i| !i.is_empty())?;
    let titled = r.get("title").is_some();
    // The hook always writes the cost_usd key, null when it lost the race, so the value is the test.
    let costed = *r.at("cost_usd") != Value::Null;
    let old = r.at("tokens").at("total").f() > 0.0 && r.at("updated").f() < since as f64;
    (!(titled && (costed || old))).then(|| id.to_string())
}

/// `r` with what `u` found, `None` when that changes nothing. A session neither source knows is left
/// as it is, never zeroed, and a measured row keeps its figures over a transcript's partial ones.
fn filled(r: &Value, u: &Usage) -> Option<Value> {
    let mut out = r.clone();
    let downgrade = !u.measured() && *r.at("usage_partial") == Value::Bool(false);
    if (u.measured() || u.transcript.is_some()) && !downgrade {
        let found = u.json();
        for k in FIELDS {
            out.put(k, found.at(k).clone());
        }
    }
    let title = u.transcript.as_ref().map_or("", |t| &t.title);
    if !title.is_empty() {
        out.put("title", Value::Str(title.into()));
    }
    (out != *r).then_some(out)
}

/// The usage of the session in row `r`: the transcript it names, else the one found on disk.
fn looked_up(id: &str, r: &Value) -> Usage {
    let named = r.at("transcript").as_str().map(PathBuf::from);
    let named = named.filter(|t| t.is_file());
    Usage::of(id, named.or_else(|| agent_core::session::transcript(id)))
}

/// Fill one registry file and count the rows changed. The sources are read first; then, under the
/// lock the register hook takes, the file is read again and only the lines looked up are replaced,
/// so a row written meanwhile is kept.
fn fill(file: &Path, since: i64, usage: impl Fn(&str, &Value) -> Usage) -> Result<usize, String> {
    let failed = |e: std::io::Error| format!("{}: {e}", file.display());
    let read = || std::fs::read(file).map_err(failed);
    let mut fills: HashMap<Vec<u8>, String> = HashMap::new();
    for line in read()?.split(|b| *b == b'\n') {
        let row = std::str::from_utf8(line).ok().and_then(json::parse);
        let Some((r, id)) = row.and_then(|r| wanting(&r, since).map(|id| (r, id))) else {
            continue;
        };
        if let Some(new) = filled(&r, &usage(&id, &r)) {
            fills.insert(line.to_vec(), new.to_json());
        }
    }
    if fills.is_empty() {
        return Ok(0);
    }
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(with_suffix(file, ".lock"))
        .map_err(failed)?;
    let _held = flock_within(lock, Mode::Exclusive, LOCK_S)
        .map_err(failed)?
        .ok_or_else(|| format!("{}: another writer held it {LOCK_S}s", file.display()))?;
    let mut n = 0;
    let mut out = Vec::new();
    for line in read()?.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
        match fills.get(line) {
            Some(new) => {
                n += 1;
                out.extend_from_slice(new.as_bytes());
            }
            None => out.extend_from_slice(line),
        }
        out.push(b'\n');
    }
    replace_private(file, &out).map_err(failed)?;
    Ok(n)
}

/// `backfill <project|--all> [--since EPOCH]`.
pub fn run(argv: &[String]) -> i32 {
    let a = match super::args(argv, &["--since"], &["--all"]) {
        Ok(a) => a,
        Err(rc) => return rc,
    };
    if a.what.is_empty() && !a.has("--all") {
        return super::usage("backfill <project|--all> [--since EPOCH]");
    }
    let root = match agent_core::store_write_dir!("sessions") {
        Ok(r) => r,
        Err(e) => {
            eprintln!("agent-usage: {e}");
            return 2;
        }
    };
    let since = agent_core::whole(a.value("--since", "")).map(|s| s as i64);
    let since = since.unwrap_or_else(|| agent_core::now() - REPAIRABLE_S);
    let project = match a.has("--all") {
        true => "",
        false => &a.what,
    };
    let (mut n, mut rc) = (0, 0);
    let files = file::files(&root, project);
    for why in &files.unread {
        eprintln!("agent-usage: {why}");
        rc = 1;
    }
    for f in files.found {
        match fill(&f, since, looked_up) {
            Ok(k) => n += k,
            Err(e) => {
                eprintln!("agent-usage: {e}");
                rc = 1;
            }
        }
    }
    eprintln!("agent-usage: backfilled {n} session(s)");
    rc
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usage::session::tests::{measured, read, usage};
    use crate::usage::transcript::Transcript;
    use fleet_base::test_util::{write, Scratch};

    fn parse(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    #[test]
    fn a_row_is_looked_up_until_it_is_titled_and_costed_or_too_old_to_cost() {
        for (row, want) in [
            (r#"{"session_id":"a","title":"t","cost_usd":1}"#, false),
            (r#"{"session_id":"a","title":"t","cost_usd":0}"#, false),
            (r#"{"session_id":"a","cost_usd":1}"#, true),
            (
                r#"{"session_id":"a","title":"t","cost_usd":null,"updated":200,"tokens":{"total":5}}"#,
                true,
            ),
            (
                r#"{"session_id":"a","title":"t","cost_usd":null,"updated":50,"tokens":{"total":5}}"#,
                false,
            ),
            (r#"{"session_id":"a","title":"t","updated":50}"#, true),
            (r#"{"title":"no id"}"#, false),
        ] {
            assert_eq!(wanting(&parse(row), 100).is_some(), want, "{row}");
        }
    }

    #[test]
    fn a_fill_never_zeroes_a_row_nor_trades_a_measured_figure_for_a_partial_one() {
        let row = parse(r#"{"session_id":"a","cost_usd":9,"usage_partial":false}"#);
        assert_eq!(filled(&row, &usage(None, None)), None);
        let titled = Transcript {
            title: "named".into(),
            ..read(1.0, &["m"])
        };
        let got = filled(&row, &usage(None, Some(titled))).unwrap();
        assert_eq!(
            got.to_json(),
            r#"{"session_id":"a","cost_usd":9,"usage_partial":false,"title":"named"}"#
        );
        let got = filled(&row, &usage(measured(&[("m", 2.5)]), None)).unwrap();
        assert_eq!(
            (got.at("cost_usd").f(), got.at("tokens").at("total").f()),
            (2.5, 15.0)
        );
    }

    #[test]
    fn only_the_filled_line_changes_and_one_written_meanwhile_stays() {
        let dir = Scratch::new("usage-backfill");
        let f = dir.0.join("p.jsonl");
        let keep = "not json\n{\"session_id\":\"b\", \"title\":\"t\",\"cost_usd\":1.50}\n";
        write(&f, &format!("{{\"session_id\":\"a\",\"n\":1}}\n{keep}"));
        let late = "{\"session_id\":\"late\"}\n";
        let n = fill(&f, 0, |id, _| {
            assert_eq!(id, "a");
            let text = std::fs::read_to_string(&f).unwrap();
            write(&f, &(text + late));
            usage(measured(&[("m", 2.5)]), None)
        });
        assert_eq!(n, Ok(1));
        let text = std::fs::read_to_string(&f).unwrap();
        let (first, rest) = text.split_once('\n').unwrap();
        assert_eq!(rest, format!("{keep}{late}"));
        assert!(
            first.starts_with(r#"{"session_id":"a","n":1,"cost_usd":2.5,"usage_source":"otel""#)
        );
    }

    #[test]
    fn a_registry_with_nothing_to_fill_is_not_rewritten() {
        let dir = Scratch::new("usage-backfill-none");
        let f = dir.0.join("p.jsonl");
        write(&f, "{\"session_id\":\"a\"}\n\n");
        assert_eq!(fill(&f, 0, |_, _| usage(None, None)), Ok(0));
        assert_eq!(
            std::fs::read_to_string(&f).unwrap(),
            "{\"session_id\":\"a\"}\n\n"
        );
        assert!(!with_suffix(&f, ".lock").exists());
    }
}
