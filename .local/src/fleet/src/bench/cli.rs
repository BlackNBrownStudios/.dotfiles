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
//!   review counts, from the outcomes in DIR and each repo's PR store array in its FILE.
//! - `review-keep-newest --ci FILE`: the CI rows, the newest of each PR only.
//! - `review-row --repo R --number N --session S --cfg JSON --pr FILE --runs FILE --paths FILE`: one
//!   merged PR's CI row from its JSON, its ledger runs and its changed paths.
//! - `review-sections --dir DIR --ci FILE --now EPOCH --days N`: the sections report; on stdin,
//!   `review-sections-table --top N` renders it.
//! - `review-prs --now EPOCH --lim JSON --off JSON --prs FILE --items FILE --branches FILE`: the open
//!   PRs classed and the idle unowned branches.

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

/// A flag's value read as one JSON value (jq's `--argjson`).
fn json_flag(c: &Call, flag: &str) -> Result<json::Value, String> {
    json::parse(need(c, flag)?).ok_or_else(|| format!("{}: {flag} is not JSON", c.op))
}

/// The values of the file a flag names (jq's `--slurpfile`).
fn slurp(c: &Call, flag: &str) -> Result<Vec<json::Value>, Fail> {
    board::values(Path::new(need(c, flag)?)).map_err(Fail::Read)
}

/// The one JSON value of the file a flag names (jq's `--argfile` on a single value).
fn first_flag(c: &Call, flag: &str) -> Result<json::Value, Fail> {
    board::first(Path::new(need(c, flag)?)).map_err(Fail::Read)
}

/// A computed value as the line jq -c prints.
fn json_line(v: json::Value) -> String {
    v.to_json() + "\n"
}

/// The newest outcome row of each session in `dir`, in session order.
fn outcome_rows(dir: &str) -> Result<Vec<json::Value>, Fail> {
    let files = outcomes::files(Path::new(dir)).map_err(Fail::Read)?;
    let rows = outcomes::newest(&files, None).map_err(Fail::Read)?;
    rows.values()
        .map(|t| {
            json::parse(t).ok_or_else(|| Fail::Read(format!("an outcome row is not JSON: {t}")))
        })
        .collect()
}

/// The one JSON value on stdin (a board report).
fn stdin_value() -> Result<json::Value, Fail> {
    let mut s = String::new();
    std::io::stdin()
        .read_to_string(&mut s)
        .map_err(|e| Fail::Read(format!("stdin: {e}")))?;
    json::stream(&s)
        .next()
        .and_then(Result::ok)
        .map(|(v, _)| v)
        .ok_or_else(|| Fail::Read("stdin holds no JSON".into()))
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
            let feed = board::first(Path::new(need(c, "--feed")?)).map_err(Fail::Read)?;
            let items = board::first(Path::new(need(c, "--items")?)).map_err(Fail::Read)?;
            print(&board::tree(&feed, &items, t))?;
        }
        op if op.starts_with("review-") => review_op(c)?,
        op => return Err(Fail::Usage(format!("no op {op}"))),
    }
    Ok(())
}

/// `store review-merged`: the PR store files come as repo and file word pairs.
fn review_merged(c: &Call) -> Result<String, Fail> {
    known_flags(c, &["--since", "--cfg", "--ci", "--dir"])?;
    if c.words.len() % 2 == 1 {
        return Err(Fail::Usage(
            "review-merged: words come as repo and file pairs".into(),
        ));
    }
    let (since, cfg) = (whole::<i64>(c, "--since")?, json_flag(c, "--cfg")?);
    let listed = c
        .words
        .chunks(2)
        .map(|w| Ok((w[0].clone(), board::first(Path::new(&w[1]))?)))
        .collect::<Result<Vec<_>, String>>()
        .map_err(Fail::Read)?;
    let (ci, rows) = (slurp(c, "--ci")?, outcome_rows(need(c, "--dir")?)?);
    review::merged(since, &cfg, &ci, &rows, &listed).map_err(Fail::Read)
}

/// `store review-row`: one merged PR's pr-ci row from its gh reads.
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
    let (number, cfg) = (json_flag(c, "--number")?, json_flag(c, "--cfg")?);
    let p = review::Pr {
        repo: need(c, "--repo")?,
        number,
        sid: need(c, "--session")?,
    };
    let (pr, runs) = (first_flag(c, "--pr")?, first_flag(c, "--runs")?);
    let f = need(c, "--paths")?;
    let paths = std::fs::read(f).map_err(|e| Fail::Read(format!("{f}: {e}")))?;
    let row = review::ci_row(p, &cfg, &pr, &runs, &String::from_utf8_lossy(&paths));
    row.map(json_line).map_err(Fail::Read)
}

/// review.sh's ops (src/bench/review.rs).
fn review_op(c: &Call) -> Result<(), Fail> {
    let text = match c.op.as_str() {
        "review-merged" => review_merged(c)?,
        "review-keep-newest" => {
            flags_only(c, &["--ci"])?;
            review::keep_newest(slurp(c, "--ci")?).map_err(Fail::Read)?
        }
        "review-row" => review_row(c)?,
        "review-sections" => {
            flags_only(c, &["--dir", "--ci", "--now", "--days"])?;
            let (t, days) = (whole::<i64>(c, "--now")?, whole::<i64>(c, "--days")?);
            let (ci, rows) = (slurp(c, "--ci")?, outcome_rows(need(c, "--dir")?)?);
            json_line(review::sections(t, days, &rows, &ci).map_err(Fail::Read)?)
        }
        "review-sections-table" => {
            flags_only(c, &["--top"])?;
            let top = whole::<i64>(c, "--top")?;
            review::sections_table(&stdin_value()?, top)
        }
        "review-prs" => {
            flags_only(
                c,
                &["--now", "--lim", "--off", "--prs", "--items", "--branches"],
            )?;
            let (t, lim, off) = (
                whole::<i64>(c, "--now")?,
                json_flag(c, "--lim")?,
                json_flag(c, "--off")?,
            );
            let (prs, items, br) = (
                slurp(c, "--prs")?,
                slurp(c, "--items")?,
                slurp(c, "--branches")?,
            );
            json_line(review::open_prs(t, &lim, &off, &prs, &items, &br).map_err(Fail::Read)?)
        }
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
        let merged = [
            "review-merged",
            "--since",
            "1",
            "--cfg",
            "{}",
            "--ci",
            "/c",
            "--dir",
            "/d",
        ];
        assert_eq!(
            run_args(&[&merged[..], &["o/r"]].concat()),
            EX_USAGE,
            "a repo with no file"
        );
        assert_eq!(run_args(&[&merged[..], &["--x", "1"]].concat()), EX_USAGE);
        assert_eq!(
            run_args(&merged.map(|a| if a == "{}" { "{" } else { a })),
            EX_USAGE
        );
        assert_eq!(
            run_args(&["review-row", "--repo", "o/r", "--number", "x"]),
            EX_USAGE
        );
        assert_eq!(run_args(&["review-sections-table", "--top", "x"]), EX_USAGE);
        assert_eq!(run_args(&["review-prs", "--now", "1"]), EX_USAGE);
        assert_eq!(run_args(&["review-nope"]), EX_USAGE);
    }

    #[test]
    fn review_reads_its_files_and_fails_on_a_bad_one() {
        let s = Scratch::new("bench-review-cli");
        let (ci, d) = (s.0.join("ci"), s.0.join("out").display().to_string());
        write(&ci, "{\"repo\":\"o/a\",\"number\":1,\"merged_epoch\":1}\n");
        let ci = ci.display().to_string();
        assert_eq!(run_args(&["review-keep-newest", "--ci", &ci]), 0);
        let merged = [
            "review-merged",
            "--since",
            "1",
            "--cfg",
            "{}",
            "--ci",
            &ci,
            "--dir",
            &d,
        ];
        assert_eq!(run_args(&merged), 0);
        assert_eq!(
            run_args(&[&merged[..], &["o/r", "/no/such/file"]].concat()),
            1
        );
        let sections = [
            "review-sections",
            "--dir",
            &d,
            "--ci",
            &ci,
            "--now",
            "9",
            "--days",
            "1",
        ];
        assert_eq!(run_args(&sections), 0);
        write(&s.0.join("bad"), "{");
        let bad = s.0.join("bad").display().to_string();
        assert_eq!(run_args(&["review-keep-newest", "--ci", &bad]), 1);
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
