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
//! - `review-merged --since EPOCH --cfg JSON --ci FILE --dir DIR [REPO FILE]...`: the merged PRs a
//!   review counts (TSV), from the outcomes in DIR and each sections REPO's PR store in its FILE.
//! - `review-keep-newest --ci FILE`: one line per PR left in FILE, the newest.
//! - `review-row --repo R --number N --session S --cfg JSON --pr FILE --runs FILE --paths FILE`: a
//!   merged PR's pr-ci.jsonl row from its gh view, its run ledger rows and its changed paths.
//! - `review-sections --dir DIR --ci FILE --now EPOCH --days N`: the sections report; on stdin,
//!   `review-sections-table --top N` renders it.
//! - `review-pr-repos`: the repo names of the PRs on stdin; `review-prs --now EPOCH --prs FILE
//!   --items FILE --branches FILE --lim JSON --off FILE` classes them and the idle branches.

use super::{board, outcomes, review};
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
    known_flags(c, known)
}

/// Refuses a flag outside `known`.
fn known_flags(c: &Call, known: &[&str]) -> Result<(), String> {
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

fn stdin_text() -> Result<String, Fail> {
    let mut s = String::new();
    std::io::stdin()
        .read_to_string(&mut s)
        .map_err(|e| Fail::Read(format!("stdin: {e}")))?;
    Ok(s)
}

/// The one JSON value on stdin (a board report).
fn stdin_value() -> Result<json::Value, Fail> {
    json::stream(&stdin_text()?)
        .next()
        .and_then(Result::ok)
        .map(|(v, _)| v)
        .ok_or_else(|| Fail::Read("stdin holds no JSON".into()))
}

/// Every JSON value on stdin (`jq -s`).
fn stdin_values() -> Result<Vec<json::Value>, Fail> {
    json::stream(&stdin_text()?)
        .map(|r| {
            r.map(|(v, _)| v)
                .map_err(|_| Fail::Read("stdin: not JSON".into()))
        })
        .collect()
}

/// A flag's value parsed as JSON (`--argjson`).
fn json_flag(c: &Call, flag: &str) -> Result<json::Value, Fail> {
    json::parse(need(c, flag)?).ok_or_else(|| Fail::Usage(format!("{}: {flag} is no JSON", c.op)))
}

/// The values in a flag's file.
fn rows(c: &Call, flag: &str) -> Result<Vec<json::Value>, Fail> {
    board::values(Path::new(need(c, flag)?)).map_err(Fail::Read)
}

/// The one value in a flag's file, null for none.
fn first_of(c: &Call, flag: &str) -> Result<json::Value, Fail> {
    board::first(Path::new(need(c, flag)?)).map_err(Fail::Read)
}

/// The rows of `--ci`; a missing file holds none, as pr-ci.jsonl before its first row.
fn ci_rows(c: &Call) -> Result<Vec<json::Value>, Fail> {
    if !Path::new(need(c, "--ci")?).exists() {
        return Ok(Vec::new());
    }
    rows(c, "--ci")
}

/// The newest outcome line of each session under `--dir` (only those in `only`), by session id.
fn newest_rows(
    c: &Call,
    only: Option<&std::collections::BTreeSet<String>>,
) -> Result<std::collections::BTreeMap<String, String>, Fail> {
    let files = outcomes::files(Path::new(need(c, "--dir")?)).map_err(Fail::Read)?;
    outcomes::newest(&files, only).map_err(Fail::Read)
}

/// The newest outcome row of each session under `--dir`, by session id.
fn newest_outcomes(c: &Call) -> Result<Vec<json::Value>, Fail> {
    newest_rows(c, None)?
        .values()
        .map(|t| {
            json::parse(t).ok_or_else(|| Fail::Read(format!("an outcome row is no JSON: {t}")))
        })
        .collect()
}

fn read_text(c: &Call, flag: &str) -> Result<String, Fail> {
    outcomes::read(Path::new(need(c, flag)?)).map_err(Fail::Read)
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
            let only = match c.flag("--rows") {
                Some(f) => Some(outcomes::ids(Path::new(f)).map_err(Fail::Read)?),
                None => None,
            };
            let rows = newest_rows(c, only.as_ref())?;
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
            let before = first_of(c, "--before")?;
            print(&board::vs(&before, &stdin_value()?))?;
        }
        "board-tree" => {
            flags_only(c, &["--feed", "--items", "--now"])?;
            let t = whole::<i64>(c, "--now")?;
            let feed = first_of(c, "--feed")?;
            let items = first_of(c, "--items")?;
            print(&board::tree(&feed, &items, t))?;
        }
        op if op.starts_with("review-") => return review_op(c),
        op => return Err(Fail::Usage(format!("no op {op}"))),
    }
    Ok(())
}

/// review-merged's words: REPO FILE pairs, each repo's PR store read whole.
fn stores(c: &Call) -> Result<Vec<(String, json::Value)>, Fail> {
    if c.words.len() % 2 == 1 {
        return Err(Fail::Usage(format!("{}: a REPO with no FILE", c.op)));
    }
    known_flags(c, &["--since", "--cfg", "--ci", "--dir"])?;
    c.words
        .chunks(2)
        .map(|p| {
            Ok((
                p[0].clone(),
                board::first(Path::new(&p[1])).map_err(Fail::Read)?,
            ))
        })
        .collect()
}

fn review_row(c: &Call) -> Result<String, Fail> {
    flags_only(
        c,
        &[
            "--repo",
            "--number",
            "--session",
            "--cfg",
            "--pr",
            "--runs",
            "--paths",
        ],
    )?;
    let (cfg, paths) = (json_flag(c, "--cfg")?, read_text(c, "--paths")?);
    let id = review::RowIn {
        repo: need(c, "--repo")?,
        number: json_flag(c, "--number")?,
        session: need(c, "--session")?,
        cfg: &cfg,
        paths: &paths,
    };
    let pr = first_of(c, "--pr")?;
    let runs = first_of(c, "--runs")?;
    Ok(review::row(&pr, &runs, &id).map_err(Fail::Read)?.to_json() + "\n")
}

fn review_prs(c: &Call) -> Result<String, Fail> {
    flags_only(
        c,
        &["--now", "--prs", "--items", "--branches", "--lim", "--off"],
    )?;
    let t = whole::<i64>(c, "--now")?;
    let off = read_text(c, "--off")?;
    let r = review::PrsIn {
        prs: rows(c, "--prs")?,
        items: rows(c, "--items")?,
        branches: rows(c, "--branches")?,
        lim: json_flag(c, "--lim")?,
        off: off
            .lines()
            .filter(|l| !l.is_empty())
            .map(str::to_owned)
            .collect(),
    };
    Ok(review::prs(t, &r).map_err(Fail::Read)?.to_json() + "\n")
}

/// The review ops: lib/review.sh's jq, its gh, Forgejo and ledger reads left to it.
fn review_op(c: &Call) -> Result<(), Fail> {
    let text = match c.op.as_str() {
        "review-merged" => {
            let s = stores(c)?;
            let (since, cfg) = (whole::<i64>(c, "--since")?, json_flag(c, "--cfg")?);
            let (outs, ci) = (newest_outcomes(c)?, ci_rows(c)?);
            review::merged(since, &cfg, &s, &outs, &ci).map_err(Fail::Read)?
        }
        "review-keep-newest" => {
            flags_only(c, &["--ci"])?;
            review::keep_newest(Path::new(need(c, "--ci")?)).map_err(Fail::Read)?;
            String::new()
        }
        "review-row" => review_row(c)?,
        "review-sections" => {
            flags_only(c, &["--dir", "--ci", "--now", "--days"])?;
            let (t, days) = (whole::<i64>(c, "--now")?, whole::<i64>(c, "--days")?);
            let (outs, ci) = (newest_outcomes(c)?, ci_rows(c)?);
            review::sections(&outs, &ci, t, days)
                .map_err(Fail::Read)?
                .to_json()
                + "\n"
        }
        "review-sections-table" => {
            flags_only(c, &["--top"])?;
            let top = whole::<i64>(c, "--top")?;
            review::sections_table(&stdin_value()?, top)
        }
        "review-pr-repos" => {
            flags_only(c, &[])?;
            let names = review::pr_repos(&stdin_values()?).map_err(Fail::Read)?;
            names.iter().map(|n| format!("{n}\n")).collect()
        }
        "review-prs" => review_prs(c)?,
        op => return Err(Fail::Usage(format!("no op {op}"))),
    };
    print(&text)
}

pub fn run(args: &[String]) -> i32 {
    match Call::parse(args, &[])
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
        assert_eq!(run_args(&["review-nope"]), EX_USAGE);
        assert_eq!(
            run_args(&["review-merged", "--since", "1", "o/s"]),
            EX_USAGE,
            "a REPO with no FILE"
        );
        assert_eq!(run_args(&["review-merged", "--keep", "1"]), EX_USAGE);
        assert_eq!(
            run_args(&["review-merged", "--since", "x", "--cfg", "{}"]),
            EX_USAGE
        );
        assert_eq!(run_args(&["review-row", "--repo", "o/s"]), EX_USAGE);
        assert_eq!(
            run_args(&["review-sections-table"]),
            EX_USAGE,
            "needs --top"
        );
        assert_eq!(
            run_args(&["review-keep-newest", "x", "--ci", "/f"]),
            EX_USAGE
        );
        assert_eq!(
            run_args(&["review-prs", "--now", "1", "--lim", "{"]),
            EX_USAGE
        );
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
