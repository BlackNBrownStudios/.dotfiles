//! The store ops of an item's taken rows and its board row's state (takes.rs), and slugify: what the
//! wrappers in lib/core.sh, add.sh and settle.sh call. Each takes its values as flags.
//!
//! slugify reads its text on stdin: add passes a whole task text, which can pass the 128 KiB a single
//! argument may hold (add-item reads it on stdin for the same reason).
//!
//! Exit: 0 done (lines for the caller on stdout, warnings on stderr); 1 a refusal as `die` said it
//! (takes-resolve, add-takes), or no answer (shape-sig); 64 a bad call, and a queue that could not be
//! read (the wrapper's store_rc stops the command on it).

use super::admitops::v;
use super::cli::EX_NO;
use super::story::{Notes, Real};
use super::storyops::{row_owner, Unread};
use super::takes::{self, Refusal};
use crate::call::Call;
use std::path::Path;

const OPS: [(&str, &[&str]); 8] = [
    ("slugify", &["--max"]),
    ("takes-resolve", &["--takes"]),
    (
        "add-takes",
        &["--takes", "--item-takes", "--own-plan", "--held"],
    ),
    ("item-takes", &["--file"]),
    ("mark-row", &["--file", "--verb"]),
    ("mark-takes", &["--file", "--verb"]),
    ("takes-do", &["--verb", "--rows"]),
    ("shape-sig", &["--project", "--key"]),
];

fn warn(lines: Vec<String>) -> i32 {
    for l in lines {
        eprintln!("{l}");
    }
    0
}

fn run(c: &Call, n: &dyn Notes) -> Result<i32, String> {
    let file = v(c, "--file");
    let verb = v(c, "--verb");
    Ok(match c.op.as_str() {
        "slugify" => return slugify(c),
        "takes-resolve" => {
            let r = takes::takes_resolve(n, v(c, "--takes"), false);
            match r.err {
                Some(e) => {
                    eprintln!("agent-queue: {e}");
                    EX_NO
                }
                None => {
                    for t in r.rows {
                        println!("{t}");
                    }
                    0
                }
            }
        }
        "add-takes" => return add_takes(c, n),
        "item-takes" => {
            for t in takes::item_takes(file) {
                println!("{t}");
            }
            0
        }
        "mark-row" => warn(takes::mark_row(n, file, verb)),
        "mark-takes" => warn(takes::mark_takes(n, file, verb)),
        "takes-do" => {
            let rows: Vec<String> = v(c, "--rows")
                .split_whitespace()
                .map(String::from)
                .collect();
            warn(takes::takes_do(n, verb, &rows))
        }
        "shape-sig" => match takes::shape_sig(n, v(c, "--project"), v(c, "--key")) {
            Some(s) => {
                println!("{s}");
                0
            }
            None => EX_NO,
        },
        _ => unreachable!("an op outside OPS"),
    })
}

/// slugify: the slug of the text on stdin, cut to `--max` (default 40).
fn slugify(c: &Call) -> Result<i32, String> {
    let max = match v(c, "--max") {
        "" => 40,
        m => m
            .parse::<usize>()
            .ok()
            .filter(|m| *m > 0)
            .ok_or(format!("slugify: --max {m} is not a count"))?,
    };
    let mut text = Vec::new();
    std::io::Read::read_to_end(&mut std::io::stdin(), &mut text)
        .map_err(|e| format!("slugify: the text on stdin: {e}"))?;
    // Lossy is exact here: every byte outside [a-z0-9] reads as `-`, and runs of `-` squeeze.
    println!("{}", takes::slugify(&String::from_utf8_lossy(&text), max));
    Ok(0)
}

/// add_takes: the add's takes as one line of `<board>:<id>` words; a refusal dies as `die` did.
fn add_takes(c: &Call, n: &dyn Notes) -> Result<i32, String> {
    let dir = Path::new(c.need("--dir")?);
    let own_plan = v(c, "--own-plan");
    // A busy lock reads as no owner, as live_owner's `$(...)` read it; any other failure stops the add.
    let owner = |row: &str| match row_owner(c, dir, own_plan, row) {
        Ok(o) => Ok(o),
        Err(Unread::Busy) => Ok(None),
        Err(Unread::Stop(e)) => Err(e),
    };
    match takes::add_takes(n, &owner, v(c, "--takes"), v(c, "--item-takes")) {
        Ok((rows, warned)) => {
            warn(warned);
            println!("{}", rows.join(" "));
            Ok(0)
        }
        Err(Refusal::Die(e)) => {
            eprintln!("agent-queue: {e}");
            Ok(EX_NO)
        }
        Err(Refusal::Stop(e)) => Err(e),
    }
}

/// The op this module owns, run; None for any other op.
pub fn op(c: &Call) -> Option<Result<i32, String>> {
    let (_, own) = OPS.iter().find(|(o, _)| *o == c.op)?;
    if let Err(e) = c.only(own) {
        return Some(Err(e));
    }
    Some(run(c, &Real))
}
