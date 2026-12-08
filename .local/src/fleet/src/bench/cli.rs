//! `fleet-bench store <op> ...`: the readers core.sh calls (its `bench_store`) until the verbs that
//! call them are ported. Not a user verb. A call the op does not know exits EX_USAGE; a store the
//! op cannot read exits 1 with nothing printed, as the jq it replaced failed.
//!
//! - `outcomes-newest --dir DIR [--rows FILE]`: the newest outcome line of each session in
//!   `DIR/*/*.jsonl`, one a line, sorted by session id; with `--rows`, only the sessions the JSON
//!   values in FILE name.
//! - `board-json --cache DIR --oldest N --now EPOCH`: board's report over the files board_reads wrote
//!   in DIR, as `jq` prints it.
//! - `board-table --oldest N` and `board-vs --before FILE`: that report, read on stdin, as text.
//! - `board-tree --feed FILE --items FILE --now EPOCH`: every open row of both lanes as epic trees.
//! - sample.sh's readers, each over the progress, estimates and scores files (a missing estimates
//!   or scores file reads as empty, a missing progress one fails), one JSON line a value: `new-estimates --now EPOCH --default-min M --basis-min N
//!   --cal-min-n N --cal-lo X --cal-hi X --progress F --estimates F --scores F`, `new-scores
//!   --progress F --estimates F --scores F`, `window-stats --since EPOCH --cap SECS --progress F`
//!   and `live --progress F --estimates F [--phases]` (latest_live with `--phases`, else live_now).
//! - The textfile lines: `bench-prom --window-h H --vitals SPEC --pipeline F --kpis F --windows F
//!   --requested F --prio F`, `projects-prom` (hub's projects JSON on stdin) and `after-merge-prom
//!   --since EPOCH` (queue items on stdin); `vitals --spec SPEC` prints BENCH_VITALS as JSON.

use super::{board, outcomes, prom, sample};
use crate::call::Call;
use crate::json;
use std::io::{Read, Write};
use std::path::Path;

pub use crate::call::EX_USAGE;

enum Fail {
    Usage(String),
    Read(String),
}

impl From<String> for Fail {
    fn from(e: String) -> Self {
        Fail::Usage(e)
    }
}

/// Refuses a word, or a flag outside `known` (a free function: `Call`'s methods are one namespace
/// across every tool's cli).
fn flags_only(c: &Call, known: &[&str]) -> Result<(), String> {
    if let Some(w) = c.words.first() {
        return Err(format!("{}: no word {w}", c.op));
    }
    match c.flags.iter().find(|(k, _)| !known.contains(&k.as_str())) {
        Some((k, _)) => Err(format!("{}: no flag {k}", c.op)),
        None => Ok(()),
    }
}

fn need<'a>(c: &'a Call, flag: &str) -> Result<&'a str, String> {
    c.flag(flag).ok_or_else(|| format!("{} needs {flag}", c.op))
}

fn whole<T: std::str::FromStr>(c: &Call, flag: &str) -> Result<T, String> {
    need(c, flag)?
        .parse()
        .map_err(|_| format!("{}: {flag} is a whole number", c.op))
}

fn stdin_bytes() -> Result<Vec<u8>, Fail> {
    let mut b = Vec::new();
    std::io::stdin()
        .read_to_end(&mut b)
        .map_err(|e| Fail::Read(format!("stdin: {e}")))?;
    Ok(b)
}

/// The one JSON value on stdin (a board report).
fn stdin_value() -> Result<json::Value, Fail> {
    json::stream(&String::from_utf8_lossy(&stdin_bytes()?))
        .next()
        .and_then(Result::ok)
        .map(|(v, _)| v)
        .ok_or_else(|| Fail::Read("stdin holds no JSON".into()))
}

/// Every JSON value on stdin, failing on one that does not parse.
fn stdin_values() -> Result<Vec<json::Value>, Fail> {
    board::parse(&stdin_bytes()?, "stdin").map_err(Fail::Read)
}

fn real(c: &Call, flag: &str) -> Result<f64, String> {
    need(c, flag)?
        .parse()
        .map_err(|_| format!("{}: {flag} is a number", c.op))
}

/// The JSON values of the file a flag names; none when it does not exist.
fn rows_at(c: &Call, flag: &str) -> Result<Vec<json::Value>, Fail> {
    sample::rows(Path::new(need(c, flag)?)).map_err(Fail::Read)
}

/// The JSON values of the file a flag names, failing when it does not exist.
fn values_at(c: &Call, flag: &str) -> Result<Vec<json::Value>, Fail> {
    board::values(Path::new(need(c, flag)?)).map_err(Fail::Read)
}

fn first_at(c: &Call, flag: &str) -> Result<json::Value, Fail> {
    board::first(Path::new(need(c, flag)?)).map_err(Fail::Read)
}

fn lines(values: &[json::Value]) -> Result<(), Fail> {
    print(
        &values
            .iter()
            .map(|v| v.to_json() + "\n")
            .collect::<String>(),
    )
}

fn print(text: &str) -> Result<(), Fail> {
    let mut out = std::io::stdout().lock();
    out.write_all(text.as_bytes())
        .and_then(|()| out.flush())
        .map_err(|e| Fail::Read(format!("stdout: {e}")))
}

fn dispatch(c: &Call) -> Result<(), Fail> {
    match c.op.as_str() {
        "outcomes-newest" => {
            flags_only(c, &["--dir", "--rows"])?;
            let dir = c
                .flag("--dir")
                .ok_or_else(|| "outcomes-newest needs --dir".to_string())?;
            let only = match c.flag("--rows") {
                Some(f) => Some(outcomes::ids(Path::new(f)).map_err(Fail::Read)?),
                None => None,
            };
            let files = outcomes::files(Path::new(dir)).map_err(Fail::Read)?;
            let rows = outcomes::newest(&files, only.as_ref()).map_err(Fail::Read)?;
            let mut out = std::io::BufWriter::new(std::io::stdout().lock());
            for text in rows.values() {
                let _ = out.write_all(text.as_bytes());
                let _ = out.write_all(b"\n");
            }
        }
        "board-json" => {
            flags_only(c, &["--cache", "--oldest", "--now"])?;
            let (oldest, t) = (whole::<usize>(c, "--oldest")?, whole::<i64>(c, "--now")?);
            let reads = board::Reads::load(Path::new(need(c, "--cache")?)).map_err(Fail::Read)?;
            let r = board::report(&reads, t, oldest).map_err(Fail::Read)?;
            print(&(r.to_pretty() + "\n"))?;
        }
        "board-table" => {
            flags_only(c, &["--oldest"])?;
            let oldest = whole::<usize>(c, "--oldest")?;
            print(&board::table(&stdin_value()?, oldest))?;
        }
        "board-vs" => {
            flags_only(c, &["--before"])?;
            let before = board::first(Path::new(need(c, "--before")?)).map_err(Fail::Read)?;
            print(&board::vs(&before, &stdin_value()?))?;
        }
        "board-tree" => {
            flags_only(c, &["--feed", "--items", "--now"])?;
            let t = whole::<i64>(c, "--now")?;
            print(&board::tree(
                &first_at(c, "--feed")?,
                &first_at(c, "--items")?,
                t,
            ))?;
        }
        _ if sample_op(c)? => {}
        _ if prom_op(c)? => {}
        op => return Err(Fail::Usage(format!("no op {op}"))),
    }
    Ok(())
}

/// sample.sh's readers; false for an op that is not one.
fn sample_op(c: &Call) -> Result<bool, Fail> {
    match c.op.as_str() {
        "new-estimates" => {
            flags_only(
                c,
                &[
                    "--now",
                    "--default-min",
                    "--basis-min",
                    "--cal-min-n",
                    "--cal-lo",
                    "--cal-hi",
                    "--progress",
                    "--estimates",
                    "--scores",
                ],
            )?;
            let pace = sample::Pace {
                default_min: real(c, "--default-min")?,
                basis_min: real(c, "--basis-min")?,
            };
            let cal = sample::Cal {
                min_n: real(c, "--cal-min-n")?,
                lo: real(c, "--cal-lo")?,
                hi: real(c, "--cal-hi")?,
            };
            let t = whole::<i64>(c, "--now")?;
            // a missing flag is a usage error before a missing progress file is a read error
            let (e, s) = (rows_at(c, "--estimates")?, rows_at(c, "--scores")?);
            let p = values_at(c, "--progress")?;
            lines(&sample::estimates(t, &pace, &cal, &p, &e, &s).map_err(Fail::Read)?)?;
        }
        "new-scores" => {
            flags_only(c, &["--progress", "--estimates", "--scores"])?;
            // a missing flag is a usage error before a missing progress file is a read error
            let (e, s) = (rows_at(c, "--estimates")?, rows_at(c, "--scores")?);
            let p = values_at(c, "--progress")?;
            lines(&sample::scores(&p, &e, &s).map_err(Fail::Read)?)?;
        }
        "window-stats" => {
            flags_only(c, &["--since", "--cap", "--progress"])?;
            let (since, cap) = (real(c, "--since")?, real(c, "--cap")?);
            lines(&sample::window(since, cap, &values_at(c, "--progress")?).map_err(Fail::Read)?)?;
        }
        "live" => {
            flags_only(c, &["--progress", "--estimates", "--phases"])?;
            let e = rows_at(c, "--estimates")?;
            let p = values_at(c, "--progress")?;
            lines(&sample::live(&p, &e, c.flag("--phases").is_some()).map_err(Fail::Read)?)?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// The textfile ops; false for an op that is not one.
fn prom_op(c: &Call) -> Result<bool, Fail> {
    match c.op.as_str() {
        "bench-prom" => {
            let f = [
                "--window-h",
                "--vitals",
                "--pipeline",
                "--kpis",
                "--windows",
                "--requested",
                "--prio",
            ];
            flags_only(c, &f)?;
            let (pipeline, kpis) = (first_at(c, "--pipeline")?, first_at(c, "--kpis")?);
            let (windows, requested, prio) = (
                values_at(c, "--windows")?,
                values_at(c, "--requested")?,
                values_at(c, "--prio")?,
            );
            let b = prom::Bench {
                window_h: need(c, "--window-h")?,
                vitals: need(c, "--vitals")?,
                pipeline: &pipeline,
                kpis: &kpis,
                windows: &windows,
                requested: &requested,
                prio: &prio,
            };
            print(&prom::bench(&b).map_err(Fail::Read)?)?;
        }
        "projects-prom" => {
            flags_only(c, &[])?;
            let hub = stdin_value()?;
            let json::Value::Arr(cards) = hub.at("cards") else {
                return Err(Fail::Read("the hub projects hold no cards array".into()));
            };
            print(&prom::projects(cards))?;
        }
        "after-merge-prom" => {
            flags_only(c, &["--since"])?;
            let since = whole::<i64>(c, "--since")?;
            print(&prom::after_merge(&stdin_values()?, since).map_err(Fail::Read)?)?;
        }
        "vitals" => {
            flags_only(c, &["--spec"])?;
            print(&(prom::vitals(need(c, "--spec")?).to_json() + "\n"))?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

pub fn run(args: &[String]) -> i32 {
    match Call::parse(args, &["--phases"])
        .map_err(Fail::Usage)
        .and_then(|c| dispatch(&c))
    {
        Ok(()) => 0,
        Err(Fail::Usage(e)) => {
            eprintln!("fleet-bench: store: {e}");
            EX_USAGE
        }
        Err(Fail::Read(e)) => {
            eprintln!("fleet-bench: store: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};

    fn run_args(a: &[&str]) -> i32 {
        run(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_call_the_op_does_not_know_is_a_usage_error() {
        assert_eq!(run_args(&[]), EX_USAGE);
        assert_eq!(run_args(&["nope"]), EX_USAGE);
        assert_eq!(run_args(&["outcomes-newest"]), EX_USAGE, "needs --dir");
        assert_eq!(run_args(&["outcomes-newest", "--dir"]), EX_USAGE);
        assert_eq!(
            run_args(&["outcomes-newest", "--dir", "/d", "--keep", "."]),
            EX_USAGE
        );
        assert_eq!(run_args(&["outcomes-newest", "x", "--dir", "/d"]), EX_USAGE);
        assert_eq!(
            run_args(&["board-json", "--cache", "/d", "--now", "1"]),
            EX_USAGE,
            "needs --oldest"
        );
        assert_eq!(
            run_args(&["board-json", "--cache", "/d", "--oldest", "x", "--now", "1"]),
            EX_USAGE
        );
        assert_eq!(
            run_args(&["board-tree", "--feed", "/f", "--items", "/i"]),
            EX_USAGE,
            "needs --now"
        );
        assert_eq!(run_args(&["board-vs"]), EX_USAGE);
        assert_eq!(run_args(&["new-scores", "--progress", "/p"]), EX_USAGE);
        assert_eq!(
            run_args(&[
                "window-stats",
                "--since",
                "x",
                "--cap",
                "1",
                "--progress",
                "/p"
            ]),
            EX_USAGE
        );
        assert_eq!(run_args(&["vitals"]), EX_USAGE);
        assert_eq!(run_args(&["after-merge-prom", "--since", "1.5"]), EX_USAGE);
    }

    #[test]
    fn a_missing_store_reads_empty_and_a_missing_input_exits_1() {
        let none = ["--progress", "/dev/null", "--estimates", "/no/such"];
        assert_eq!(run_args(&[&["live", "--phases"][..], &none].concat()), 0);
        assert_eq!(
            run_args(&[&["new-scores", "--scores", "/no/such"][..], &none].concat()),
            0
        );
        let lost = ["--progress", "/no/such", "--estimates", "/dev/null"];
        assert_eq!(run_args(&[&["live"][..], &lost].concat()), 1);
        let f = [
            "--window-h",
            "24",
            "--vitals",
            "",
            "--pipeline",
            "/no/such",
            "--kpis",
            "/no/such",
        ];
        let rows = [
            "--windows",
            "/no/such",
            "--requested",
            "/no/such",
            "--prio",
            "/no/such",
        ];
        assert_eq!(run_args(&[&["bench-prom"][..], &f, &rows].concat()), 1);
    }

    #[test]
    fn an_empty_store_prints_nothing_and_a_bad_one_exits_1() {
        assert_eq!(run_args(&["outcomes-newest", "--dir", "/no/such/dir"]), 0);
        let s = Scratch::new("bench-cli");
        write(&s.0.join("p/1.jsonl"), "{\"session_id\":\n");
        let d = s.0.display().to_string();
        assert_eq!(run_args(&["outcomes-newest", "--dir", &d]), 1);
        write(&s.0.join("p/1.jsonl"), "{}\n");
        let rows = s.0.join("rows").display().to_string();
        assert_eq!(
            run_args(&["outcomes-newest", "--dir", &d, "--rows", &rows]),
            1,
            "no rows file"
        );
        write(&s.0.join("rows"), "");
        assert_eq!(
            run_args(&["outcomes-newest", "--dir", &d, "--rows", &rows]),
            0
        );
    }
}
