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
//! - The red routes (routes.rs), each taking the settings routes.sh passes (`--routes --watches
//!   --state --skills --system-skills --alert-watch --notes --key-ere --reserved-ere`):
//!   `watch-row W`, `watch-fault W`, `watch-title W SINCE`, `triage-shape KIND NAME`,
//!   `triage-route` (rows on stdin), `triage-lookup KEY...`, `triage-coverage --agents DIR`; and
//!   with none of them, `watch-key TITLE` and `triage-owned-closed --pairs LINES` (the feed on stdin).

use super::{board, outcomes, routes};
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

/// The settings every routes op but watch-key and triage-owned-closed reads.
const ROUTE_FLAGS: [&str; 9] = [
    "--routes",
    "--watches",
    "--state",
    "--skills",
    "--system-skills",
    "--alert-watch",
    "--notes",
    "--key-ere",
    "--reserved-ere",
];

/// A routes op's settings and its words, exactly `n` of them (any number for `None`); `extra` are
/// the op's own flags.
fn routes_ctx<'a>(
    c: &'a Call,
    n: Option<usize>,
    extra: &[&str],
) -> Result<(routes::Ctx, &'a [String]), String> {
    let known: Vec<&str> = ROUTE_FLAGS.iter().chain(extra).copied().collect();
    if let Some((k, _)) = c.flags.iter().find(|(k, _)| !known.contains(&k.as_str())) {
        return Err(format!("{}: no flag {k}", c.op));
    }
    if n.is_some_and(|n| n != c.words.len()) {
        return Err(format!("{} takes {} words", c.op, n.unwrap_or(0)));
    }
    let ctx = routes::Ctx::new(
        need(c, "--routes")?,
        need(c, "--watches")?,
        need(c, "--state")?,
        need(c, "--skills")?,
        whole(c, "--system-skills")?,
        need(c, "--alert-watch")?,
        need(c, "--notes")?,
        need(c, "--key-ere")?,
        need(c, "--reserved-ere")?,
    );
    Ok((ctx, &c.words))
}

fn stdin_text() -> Result<String, Fail> {
    let mut s = String::new();
    std::io::stdin()
        .read_to_string(&mut s)
        .map_err(|e| Fail::Read(format!("stdin: {e}")))?;
    Ok(s)
}

/// A line of text, or nothing for none.
fn line(text: &str) -> String {
    if text.is_empty() {
        String::new()
    } else {
        format!("{text}\n")
    }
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
        _ => return routes_op(c),
    }
    Ok(())
}

/// The red routes ops (routes.rs).
fn routes_op(c: &Call) -> Result<(), Fail> {
    match c.op.as_str() {
        "watch-row" => {
            let (ctx, w) = routes_ctx(c, Some(1), &[])?;
            print(&line(&ctx.watch_row(&w[0])))?;
        }
        "watch-fault" => {
            let (ctx, w) = routes_ctx(c, Some(1), &[])?;
            print(&ctx.watch_fault(&w[0]))?;
        }
        "watch-title" => {
            let (ctx, w) = routes_ctx(c, Some(2), &[])?;
            print(&line(&ctx.watch_title(&w[0], &w[1])))?;
        }
        "watch-key" => {
            if c.words.len() != 1 || !c.flags.is_empty() {
                return Err(Fail::Usage("watch-key takes one title".into()));
            }
            print(&line(&routes::watch_key(&c.words[0])))?;
        }
        "triage-shape" => {
            let (ctx, w) = routes_ctx(c, Some(2), &[])?;
            print(&line(&ctx.triage_shape(&w[0], &w[1])))?;
        }
        "triage-route" => {
            let (mut ctx, _) = routes_ctx(c, Some(0), &[])?;
            let rows = stdin_text()?;
            print(&ctx.triage_route(&rows))?;
        }
        "triage-lookup" => {
            let (mut ctx, keys) = routes_ctx(c, None, &[])?;
            print(&ctx.triage_lookup(keys))?;
        }
        "triage-coverage" => {
            let (mut ctx, _) = routes_ctx(c, Some(0), &["--agents"])?;
            print(&ctx.triage_coverage(need(c, "--agents")?))?;
        }
        "triage-owned-closed" => {
            flags_only(c, &["--pairs"])?;
            let pairs = need(c, "--pairs")?;
            print(&routes::owned_closed(pairs, &stdin_text()?))?;
        }
        op => return Err(Fail::Usage(format!("no op {op}"))),
    }
    Ok(())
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
        assert_eq!(run_args(&["watch-key"]), EX_USAGE, "needs a title");
        assert_eq!(run_args(&["watch-key", "a", "--x", "1"]), EX_USAGE);
        assert_eq!(
            run_args(&["watch-row", "w"]),
            EX_USAGE,
            "needs the settings"
        );
        assert_eq!(
            run_args(&["triage-owned-closed"]),
            EX_USAGE,
            "needs --pairs"
        );
        let mut all: Vec<&str> = vec!["watch-row"];
        for f in ROUTE_FLAGS {
            all.extend([f, "1"]);
        }
        assert_eq!(run_args(&all), EX_USAGE, "watch-row takes one word");
        all.push("w");
        assert_eq!(run_args(&all), 0, "a watch with no manifest has no row");
        all.extend(["--agents", "/d"]);
        assert_eq!(run_args(&all), EX_USAGE, "watch-row has no --agents");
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
