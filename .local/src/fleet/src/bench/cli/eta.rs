//! The ETA and forecast ops, over sample.rs and forecast.rs:
//!
//! - The ETA readers over live rows on stdin: `eta [--json|--cells|--report]` (cmd_eta's table,
//!   its JSON lines, the kpi cells, or report's table with each bucket) and `accuracy --scores F
//!   --cal-min-n N --cal-lo X --cal-hi X [--text]` (one object a basis kind, or report's lines).
//! - `forecast --now EPOCH --win H --names F --queue F (--items F|--no-items) --iphases F --slots N
//!   --flow F --default-min M --basis-min N --cal-min-n N --cal-lo X --cal-hi X --map F --live F
//!   --pace F --scores F`: forecast_json's document, the schedule, band, drain and placed queue items
//!   (forecast.rs); `forecast-text` prints that document, on stdin, as cmd_forecast's lines.

use super::{
    first_at, flags_only, forecast, need, number, print, print_lines, real, rows_at, sample,
    stdin_value, stdin_values, text_of, values_of, whole, Call, Fail,
};

pub(super) fn cal_of(c: &Call) -> Result<sample::Cal, String> {
    Ok(sample::Cal {
        min_n: real(c, "--cal-min-n")?,
        lo: real(c, "--cal-lo")?,
        hi: real(c, "--cal-hi")?,
    })
}

/// The ETA and forecast ops; false for an op that is not one.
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
        "forecast" => forecast_cmd(c)?,
        "forecast-text" => {
            flags_only(c, &[])?;
            print(&forecast::text(&stdin_value()?).map_err(Fail::Read)?)?
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// forecast: forecast_json's object over the live rows, the queue and the agent queue's items.
fn forecast_cmd(c: &Call) -> Result<(), Fail> {
    let f = [
        "--now",
        "--win",
        "--names",
        "--queue",
        "--items",
        "--no-items",
        "--iphases",
        "--slots",
        "--flow",
        "--default-min",
        "--basis-min",
        "--cal-min-n",
        "--cal-lo",
        "--cal-hi",
        "--map",
        "--live",
        "--pace",
        "--scores",
    ];
    flags_only(c, &f)?;
    let (t, win) = (whole::<i64>(c, "--now")?, number(c, "--win")?);
    let pace = sample::Pace {
        default_min: real(c, "--default-min")?,
        basis_min: real(c, "--basis-min")?,
    };
    let cal = cal_of(c)?;
    let slots = need(c, "--slots")?;
    // the pace rows (10 MB) are read first: the caller may still be reading the items it pipes in (epics_read_forecast)
    let (live, progress) = (values_of(c, "--live")?, values_of(c, "--pace")?);
    let scores = rows_at(c, "--scores")?;
    let (names, iphases) = (first_at(c, "--names")?, first_at(c, "--iphases")?);
    let (flow, map) = (first_at(c, "--flow")?, first_at(c, "--map")?);
    let queue = text_of(Some(need(c, "--queue")?))?;
    let items = match c.flag("--no-items") {
        Some(_) => None,
        None => Some(text_of(Some(need(c, "--items")?))?),
    };
    let fc = forecast::forecast(&forecast::Input {
        t,
        win,
        names: &names,
        queue: &queue,
        items: items.as_deref(),
        iphases: &iphases,
        slots,
        flow: &flow,
        pace: &pace,
        cal: &cal,
        map: &map,
        live: &live,
        progress: &progress,
        scores: &scores,
    })
    .map_err(Fail::Read)?;
    print(&(fc.to_json() + "\n"))
}

#[cfg(test)]
mod tests {
    use crate::call::EX_USAGE;
    use crate::test_util::{write, Scratch};

    fn run_args(a: &[&str]) -> i32 {
        super::super::run(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn the_eta_forecast_and_accuracy_ops_check_their_settings() {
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
        assert_eq!(run_args(&["forecast-text", "x"]), EX_USAGE);
        assert_eq!(
            run_args(&["forecast", "--now", "1"]),
            EX_USAGE,
            "needs the rest"
        );
        let (e, n) = (sc.0.join("e"), sc.0.join("n"));
        write(&e, "{}");
        write(&n, "");
        let (ep, np) = (e.to_str().unwrap(), n.to_str().unwrap());
        let mut f = forecast_args(ep, np, "02");
        assert_eq!(run_args(&f), 0);
        f.splice(9..10, ["--items", np]);
        assert_eq!(run_args(&f), 0, "no queued items");
    }

    /// A forecast op line over the empty files `ep` (`{}`) and `np`, with no items.
    fn forecast_args<'a>(ep: &'a str, np: &'a str, slots: &'a str) -> Vec<&'a str> {
        let mut f = vec!["forecast", "--now", "100", "--win", "24", "--names", ep];
        f.extend([
            "--queue",
            np,
            "--no-items",
            "--iphases",
            ep,
            "--slots",
            slots,
        ]);
        f.extend([
            "--flow",
            ep,
            "--default-min",
            "30",
            "--basis-min",
            "2",
            "--map",
            ep,
        ]);
        f.extend(["--live", np, "--pace", np, "--scores", np]);
        f.extend(["--cal-min-n", "1", "--cal-lo", "0.5", "--cal-hi", "3"]);
        f
    }

    #[test]
    fn the_items_block_reads_its_slots() {
        let sc = Scratch::new("cli-forecast-slots");
        let (e, n) = (sc.0.join("e"), sc.0.join("n"));
        write(&e, "{}");
        write(&n, "");
        let (ep, np) = (e.to_str().unwrap(), n.to_str().unwrap());
        let items = |slots| {
            let mut f = forecast_args(ep, np, slots);
            f.splice(9..10, ["--items", np]);
            run_args(&f)
        };
        assert_eq!(items(""), 0, "no slots known reads as one slot");
        assert_eq!(items("x"), 1, "the items block needs a number of slots");
    }
}
