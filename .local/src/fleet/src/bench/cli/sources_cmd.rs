//! The sources and sizes ops (sources.rs, sizes.rs):
//!
//! - `source-attr --now EPOCH --days N --step MIN --sources FILE --pts FILE --first FILE --usd FILE
//!   --holds FILE --harnesses FILE --outcomes-dir DIR --items FILE`: source_attr's object, compact.
//!   Each of the five reads takes a `--no-` switch (`--no-sources`, `--no-pts`, `--no-first`,
//!   `--no-usd`, `--no-holds`) for one that failed; a source list that did not read leaves the rest
//!   null.
//! - `sources-brief`: that object, read on stdin, without its per-session map; exit 1 when the
//!   sources were unreadable. `sources-table`: the same, as the table.
//! - `sizes --now EPOCH --days N --bands-days N --min N --items FILE --roadmap-cmd CMD
//!   [--json|--check]`: the size table, or its JSON; `--check` prints the band row and exits 1 when
//!   inverted, 2 when it is unreadable. The roadmaps are asked of CMD, once for each project the
//!   items' `row:` names.

use super::{flags_only, need, print, stdin_value, text_flag, whole, Fail};
use crate::bench::{board, outcomes, sizes, sources};
use crate::call::Call;
use std::path::Path;

/// The five reads source-attr takes, each with a `--no-` switch for one that failed.
const READS: [&str; 5] = ["--sources", "--pts", "--first", "--usd", "--holds"];

/// The `--no-` switches, which cli.rs's `run` adds to its SWITCHES.
pub(super) const NO_READS: [&str; 5] = [
    "--no-sources",
    "--no-pts",
    "--no-first",
    "--no-usd",
    "--no-holds",
];

/// The sources or sizes op: its exit code.
pub(super) fn op(c: &Call) -> Result<i32, Fail> {
    match c.op.as_str() {
        "source-attr" => source_attr_op(c).map(|()| 0),
        "sources-brief" => sources_brief(c),
        "sources-table" => {
            flags_only(c, &[])?;
            print(&sources::table(&stdin_value()?).map_err(Fail::Read)?).map(|()| 0)
        }
        _ => sizes_op(c),
    }
}

/// source-attr: the sources, what each spent and which landed on it, over what bash gathered.
fn source_attr_op(c: &Call) -> Result<(), Fail> {
    let mut known = vec![
        "--now",
        "--days",
        "--step",
        "--harnesses",
        "--outcomes-dir",
        "--items",
    ];
    known.extend(READS);
    known.extend(NO_READS);
    flags_only(c, &known)?;
    let [rows, pts, first, usd, holds] = READS.map(|f| text_flag(c, f));
    let rows = rows?.and_then(|t| sources::arrays(&t));
    let [pts, first, usd, holds] =
        [pts, first, usd, holds].map(|t| t.map(|t| t.and_then(|t| sources::object(&t))));
    // the outcome store the jq read through outcomes_newest: a store it could not read left none
    let outcomes = outcomes::files(Path::new(need(c, "--outcomes-dir")?))
        .and_then(|f| outcomes::newest(&f, None))
        .unwrap_or_default();
    let i = sources::Inputs {
        now: whole(c, "--now")?,
        days: whole(c, "--days")?,
        step: whole(c, "--step")?,
        holds: if rows.is_some() { holds? } else { None },
        rows,
        pts: pts?,
        first: first?,
        usd: usd?,
        harnesses: sources::harnesses(Path::new(need(c, "--harnesses")?)),
        outcomes,
        items: board::values(Path::new(need(c, "--items")?)).map_err(Fail::Read)?,
    };
    print(&(sources::report(&i).map_err(Fail::Read)?.to_json() + "\n"))
}

/// sources-brief: source_attr without its sessions; exit 1, printing nothing, when the sources were
/// unreadable.
fn sources_brief(c: &Call) -> Result<i32, Fail> {
    flags_only(c, &[])?;
    match sources::brief(&stdin_value()?) {
        Some(j) => print(&(j.to_json() + "\n")).map(|()| 0),
        None => Ok(1),
    }
}

/// sizes: the table, or with `--json` the object; `--check` prints the band row and exits on its status.
fn sizes_op(c: &Call) -> Result<i32, Fail> {
    flags_only(
        c,
        &[
            "--now",
            "--days",
            "--bands-days",
            "--min",
            "--items",
            "--roadmap-cmd",
            "--json",
            "--check",
        ],
    )?;
    let check = c.flag("--check").is_some();
    let items = match board::values(Path::new(need(c, "--items")?)) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("fleet-bench: store: sizes: the done queue items are unreadable ({e})");
            return Ok(if check { 2 } else { 1 });
        }
    };
    let rows = sizes::fetch(need(c, "--roadmap-cmd")?, &items);
    let i = sizes::Inputs {
        now: whole(c, "--now")?,
        days: whole(c, "--days")?,
        bdays: whole(c, "--bands-days")?,
        min: whole(c, "--min")?,
        items,
        rows,
    };
    let j = match sizes::report(&i) {
        Ok(j) => j,
        Err(e) => {
            eprintln!("fleet-bench: store: sizes: {e}");
            return Ok(if check { 2 } else { 1 });
        }
    };
    if check {
        print(&sizes::bands_line(&j))?;
        return Ok(sizes::code(&j));
    }
    if c.flag("--json").is_some() {
        print(&(j.to_json() + "\n"))?;
    } else {
        print(&sizes::tables(&j))?;
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use crate::call::EX_USAGE;
    use crate::test_util::{write, Scratch};

    fn run_args(a: &[&str]) -> i32 {
        super::super::run(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn the_source_attr_op_refuses_what_it_does_not_know_and_fails_with_nothing_printed() {
        let s = Scratch::new("bench-cli-sources");
        let (items, out) = (
            s.0.join("items").display().to_string(),
            s.0.join("o").display().to_string(),
        );
        write(&s.0.join("items"), "");
        let base = [
            "source-attr",
            "--now",
            "1800000000",
            "--days",
            "28",
            "--step",
            "15",
            "--harnesses",
            "/no/such",
            "--outcomes-dir",
            &out,
            "--items",
            &items,
        ];
        let reads = super::NO_READS;
        assert_eq!(
            run_args(&[&base[..], &reads].concat()),
            0,
            "nothing read is still an object"
        );
        assert_eq!(run_args(&base), EX_USAGE, "no --sources file");
        assert_eq!(
            run_args(&[&base[..], &reads, &["--bogus", "x"]].concat()),
            EX_USAGE
        );
        write(&s.0.join("items"), "{");
        assert_eq!(
            run_args(&[&base[..], &reads].concat()),
            1,
            "items that are not JSON"
        );
        assert_eq!(run_args(&["sources-brief", "x"]), EX_USAGE);
    }

    #[test]
    fn the_sizes_op_fails_on_unreadable_items_and_trips_only_on_a_bad_band() {
        let s = Scratch::new("bench-cli-sizes");
        let items = s.0.join("items").display().to_string();
        write(&s.0.join("items"), "{");
        let sizes = |more: &[&str]| {
            let a = [
                "sizes",
                "--now",
                "1800000000",
                "--days",
                "28",
                "--bands-days",
                "7",
                "--min",
                "2",
            ];
            run_args(&[&a[..], &["--roadmap-cmd", "true", "--items", &items], more].concat())
        };
        assert_eq!(sizes(&[]), 1, "the items are unreadable");
        assert_eq!(sizes(&["--check"]), 2);
        write(&s.0.join("items"), "");
        assert_eq!(sizes(&[]), 0);
        assert_eq!(sizes(&["--json"]), 0);
        assert_eq!(
            sizes(&["--check"]),
            0,
            "no items leaves every band thin, which is not a trip"
        );
        assert_eq!(sizes(&["--bogus"]), EX_USAGE);
    }
}
