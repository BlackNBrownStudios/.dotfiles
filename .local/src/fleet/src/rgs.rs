//! rgs: search and read in one call, over rg's own arguments (`rgs [rg flags] PATTERN [PATH...]`).
//!
//! Why: in the 3 days to 2026-12-11, 65% of the fleet's locate_then_read pairs (claude-recall
//! tool-calls) started with a grep over a directory, not over the file read after it. `rg -n -C 20`
//! over a tree can print every hit's 41 lines, so sessions listed the hits, then read one with
//! `sed -n`: two responses (ar-8972).

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::FileTypeExt;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

const USAGE: &str =
    "rgs: search and read in one call. Takes rg's own arguments (rgs [rg flags] PATTERN [PATH...]).

When the hits are few (RGS_MAX_HITS, default 5 matching lines) it prints each with RGS_CONTEXT
(default 20) lines around it, numbered as `rg -n -C` prints them, so no second call slices the
file. When they are more it prints the numbered hit list (at most 60 lines) and a
last line saying how many there were, the same list `rg -n` gives. Lines are cut at 300 columns.";

/// The most hit lines a many-hit call lists.
const LIST: usize = 60; // mechanism: the list fits one read of the context, the same cap the bash tool had
const CUT: [&str; 3] = ["--max-columns", "300", "--max-columns-preview"];

/// A call that already asks for an output shape (-l, -c, -o, --json, --files, -A, -B, -C, or a
/// short flag cluster holding one) runs as `rg -n` with its own arguments.
fn asks_a_shape(a: &str) -> bool {
    const LONG: [&str; 7] = [
        "--json",
        "--files",
        "--files-with-matches",
        "--files-without-match",
        "--count",
        "--count-matches",
        "--only-matching",
    ];
    const LONG_PREFIX: [&str; 3] = ["--context", "--after-context", "--before-context"];
    if LONG.contains(&a) || LONG_PREFIX.iter().any(|p| a.starts_with(p)) {
        return true;
    }
    let mut cs = a.chars();
    cs.next() == Some('-')
        && cs.next().is_some_and(|c| c != '-')
        && a[1..].contains(['l', 'c', 'o', 'A', 'B', 'C'])
}

/// `(hits, files)` from `rg --count --with-filename` lines: each line's last `:` field, as awk's `$NF`.
fn tally(counts: &str) -> (u64, u64) {
    counts.lines().fold((0, 0), |(n, f), l| {
        let last = l.rsplit(':').next().unwrap_or("");
        (n + last.trim().parse::<u64>().unwrap_or(0), f + 1)
    })
}

/// Stdin that is a pipe or a file: two passes would read it twice, the second time empty.
fn stdin_has_data() -> bool {
    std::fs::metadata("/dev/stdin")
        .map(|m| m.file_type().is_fifo() || m.is_file())
        .unwrap_or(false)
}

/// `exec rg <pre> <args>`: returns only when rg could not start.
fn exec_rg(pre: &[&str], args: &[String]) -> i32 {
    let e = Command::new("rg").args(pre).args(args).exec();
    eprintln!("rgs: rg: {e}");
    fleet_base::exec_rc(&e)
}

pub fn main(args: &[String]) -> i32 {
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help") {
        println!("{USAGE}");
        return 0;
    }
    if stdin_has_data() || args.iter().any(|a| asks_a_shape(a)) {
        return exec_rg(&["-n"], args);
    }
    // mechanism: the output shape of one call, which the caller sets per call
    let ctx = fleet_base::var_or("RGS_CONTEXT", "20");
    let max: u64 = fleet_base::var_or("RGS_MAX_HITS", "5").parse().unwrap_or(5);

    // Matching lines per file. With none (no match, or only errors) the one rg call prints what rg
    // prints and exits as it does; an unreadable file among readable ones keeps its error and exit 2.
    let (_, counts) = fleet_base::code_and_out(
        Command::new("rg")
            .args(["--count", "--with-filename", "--no-messages"])
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    );
    if counts.trim().is_empty() {
        return exec_rg(&["-n"], args);
    }
    let (hits, files) = tally(&counts);
    if hits <= max {
        let mut pre = vec!["-n", "--with-filename", "-C", &ctx];
        pre.extend(CUT);
        return exec_rg(&pre, args);
    }

    let mut cmd = Command::new("rg");
    cmd.args(["-n", "--with-filename"]).args(CUT).args(args);
    let rc = match fleet_base::spawn(cmd.stdout(Stdio::piped())) {
        Ok(mut child) => {
            let mut out = std::io::stdout().lock();
            if let Some(so) = child.stdout.take() {
                // Read to the end so rg never dies of a closed pipe; print only the first LIST lines.
                for line in BufReader::new(so)
                    .split(b'\n')
                    .map_while(Result::ok)
                    .take(LIST)
                {
                    let _ = out.write_all(&line);
                    let _ = out.write_all(b"\n");
                }
            }
            child.wait().map(fleet_base::rc_of).unwrap_or(1)
        }
        Err(e) => {
            eprintln!("rgs: rg: {e}");
            fleet_base::exec_rc(&e)
        }
    };
    println!("rgs: {hits} hits in {files} files, over {max}, so listed without context; narrow the pattern or path for their lines");
    rc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shape_flag_alone_or_in_a_short_cluster_runs_rg_as_given() {
        for a in [
            "-l",
            "-c",
            "-A3",
            "-C5",
            "-B",
            "-il",
            "-nC5",
            "--json",
            "--files-with-matches",
            "--context=3",
        ] {
            assert!(asks_a_shape(a), "{a}");
        }
        for a in [
            "-n",
            "-i",
            "-g",
            "*.sh",
            "foo",
            "--glob",
            "-",
            "--no-ignore",
        ] {
            assert!(!asks_a_shape(a), "{a}");
        }
    }

    #[test]
    fn the_tally_counts_by_the_last_field_so_a_colon_in_a_path_is_fine() {
        assert_eq!(tally("src/a.sh:4\nsrc/b.sh:3"), (7, 2));
        assert_eq!(tally("src/a:b.sh:6"), (6, 1));
    }
}
