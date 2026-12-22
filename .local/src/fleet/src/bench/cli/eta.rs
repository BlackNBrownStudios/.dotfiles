//! The ETA ops, over sample.rs:
//!
//! - The ETA readers over live rows on stdin: `eta [--json|--cells|--report]` (cmd_eta's table,
//!   its JSON lines, the kpi cells, or report's table with each bucket) and `accuracy --scores F
//!   --cal-min-n N --cal-lo X --cal-hi X [--text]` (one object a basis kind, or report's lines).
//!
//! The forecast and epics documents are built in process (native/epics_run.rs); no op carries them.

use super::{flags_only, print, print_lines, real, rows_at, sample, stdin_values, Call, Fail};

pub(super) fn cal_of(c: &Call) -> Result<sample::Cal, String> {
    Ok(sample::Cal {
        min_n: real(c, "--cal-min-n")?,
        lo: real(c, "--cal-lo")?,
        hi: real(c, "--cal-hi")?,
    })
}

/// The ETA ops; false for an op that is not one.
pub(super) fn op(c: &Call) -> Result<bool, Fail> {
    match c.op.as_str() {
        "eta" => {
            flags_only(c, &["--json", "--cells", "--report"])?;
            let rows = stdin_values()?;
            match (c.flag("--json"), c.flag("--cells")) {
                (Some(_), _) => {
                    print_lines(&rows.iter().map(sample::eta_json).collect::<Vec<_>>())?
                }
                (_, Some(_)) => print_lines(&[sample::eta_cells(&rows).map_err(Fail::Read)?])?,
                _ => {
                    let bucket = c.flag("--report").is_some();
                    let out: String = rows
                        .iter()
                        .map(|r| sample::eta_line(r, bucket) + "\n")
                        .collect();
                    print(&out)?
                }
            }
        }
        "accuracy" => {
            flags_only(
                c,
                &["--scores", "--cal-min-n", "--cal-lo", "--cal-hi", "--text"],
            )?;
            let cal = cal_of(c)?;
            let acc = sample::accuracy(&rows_at(c, "--scores")?, &cal).map_err(Fail::Read)?;
            match c.flag("--text") {
                Some(_) => print(
                    &sample::accuracy_lines(&acc)
                        .iter()
                        .map(|l| l.clone() + "\n")
                        .collect::<String>(),
                )?,
                None => print_lines(&acc)?,
            }
        }
        _ => return Ok(false),
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use fleet_base::call::EX_USAGE;
    use fleet_base::test_util::Scratch;

    fn run_args(a: &[&str]) -> i32 {
        super::super::run(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn the_eta_and_accuracy_ops_check_their_settings() {
        assert_eq!(run_args(&["eta", "x"]), EX_USAGE, "eta takes no word");
        assert_eq!(
            run_args(&["accuracy", "--scores", "/no/such"]),
            EX_USAGE,
            "needs --cal-*"
        );
        let sc = Scratch::new("cli-forecast-ops");
        let none = sc.0.join("none");
        let cal = ["--cal-min-n", "1", "--cal-lo", "0.5", "--cal-hi", "3"];
        let acc = [&["accuracy", "--scores", none.to_str().unwrap()][..], &cal].concat();
        assert_eq!(run_args(&acc), 0, "a missing score store reads empty");
    }
}
