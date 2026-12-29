//! The sources and sizes ops (sources.rs, sources_read.rs, sizes.rs):
//!
//! - `sources-brief`: source_attr's object (sources_read.rs), read on stdin, without its per-session map; exit 1 when the
//!   sources were unreadable. `sources-table`: the same, as the table.
//! - `sizes --now EPOCH --days N --bands-days N --min N --items FILE --roadmap-cmd CMD
//!   [--json|--check]`: the size table, or its JSON; `--check` prints the band row and exits 1 when
//!   inverted, 2 when it is unreadable. The roadmaps are asked of CMD, once for each project the
//!   items' `row:` names.

use super::{flags_only, need, print, stdin_value, whole, Fail};
use crate::bench::{board, sizes, sources};
use fleet_base::call::Call;
use std::path::Path;

/// The sources or sizes op: its exit code.
pub(super) fn op(c: &Call) -> Result<i32, Fail> {
    match c.op.as_str() {
        "sources-brief" => sources_brief(c),
        "sources-table" => {
            flags_only(c, &[])?;
            print(&sources::table(&stdin_value()?).map_err(Fail::Read)?).map(|()| 0)
        }
        _ => sizes_op(c),
    }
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
    use fleet_base::call::EX_USAGE;
    use fleet_base::test_util::{write, Scratch};

    fn run_args(a: &[&str]) -> i32 {
        super::super::run(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn the_sources_brief_op_takes_no_words() {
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
