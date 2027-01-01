//! The sizes op (sizes.rs):
//!
//! - `sizes --now EPOCH --days N --min N --items FILE --roadmap-cmd CMD [--json]`: the size
//!   table, or its JSON. The roadmaps are asked of CMD, once for each project the items' `row:`
//!   names.

use super::{flags_only, need, print, whole, Fail};
use crate::bench::{board, sizes};
use fleet_base::call::Call;
use std::path::Path;

/// sizes: the table, or with `--json` the object.
pub(super) fn sizes(c: &Call) -> Result<i32, Fail> {
    flags_only(
        c,
        &[
            "--now",
            "--days",
            "--min",
            "--items",
            "--roadmap-cmd",
            "--json",
        ],
    )?;
    let items = match board::values(Path::new(need(c, "--items")?)) {
        Ok(v) => v,
        Err(e) => {
            crate::bench::stream::err_line(&format!(
                "fleet-bench: store: sizes: the done queue items are unreadable ({e})"
            ));
            return Ok(1);
        }
    };
    let rows = sizes::fetch(need(c, "--roadmap-cmd")?, &items);
    let i = sizes::Inputs {
        now: whole(c, "--now")?,
        days: whole(c, "--days")?,
        min: whole(c, "--min")?,
        items,
        rows,
    };
    let j = match sizes::report(&i) {
        Ok(j) => j,
        Err(e) => {
            crate::bench::stream::err_line(&format!("fleet-bench: store: sizes: {e}"));
            return Ok(1);
        }
    };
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
    fn the_sizes_op_fails_on_unreadable_items() {
        let s = Scratch::new("bench-cli-sizes");
        let items = s.0.join("items").display().to_string();
        write(&s.0.join("items"), "{");
        let sizes = |more: &[&str]| {
            let a = ["sizes", "--now", "1800000000", "--days", "28", "--min", "2"];
            run_args(&[&a[..], &["--roadmap-cmd", "true", "--items", &items], more].concat())
        };
        assert_eq!(sizes(&[]), 1, "the items are unreadable");
        write(&s.0.join("items"), "");
        assert_eq!(sizes(&[]), 0);
        assert_eq!(sizes(&["--json"]), 0);
        assert_eq!(sizes(&["--check"]), EX_USAGE, "the band check is gone");
        assert_eq!(sizes(&["--bogus"]), EX_USAGE);
    }
}
