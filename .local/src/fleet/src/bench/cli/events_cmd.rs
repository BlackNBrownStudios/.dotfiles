//! The ops over the chain event log (events.rs), as cli.rs documents them: `churn`, and the
//! `<churn>` flags kpi-live and kpi-trend take too, and `inflow`.

use super::{flags_only, need, print, text_flag, whole, Fail};
use crate::bench::{board, churn, events, inflow};
use fleet_base::call::Call;
use fleet_base::json;
use std::path::Path;

/// The `<churn>` flags.
pub(super) const CHURN: [&str; 3] = ["--ingest", "--merges", "--no-merges"];

/// The project whose chain events churn counts.
const CHURN_PROJECT: &str = "agent-runtime";

/// The churn or inflow op: its exit code.
pub(super) fn op(c: &Call) -> Result<i32, Fail> {
    match c.op.as_str() {
        "churn" => churn_op(c),
        _ => inflow_op(c).map(|()| 0),
    }
}

/// The churn record over the `<churn>` flags; `None` where the chain event log cannot be read, or
/// churn_rows' jq failed on the events.
pub(super) fn churn_in(c: &Call) -> Result<Option<churn::Churn>, Fail> {
    let Ok(ev) = events::read(Path::new(need(c, "--ingest")?), CHURN_PROJECT) else {
        return Ok(None);
    };
    let merges = text_flag(c, "--merges")?.and_then(|t| churn::merges(&t));
    Ok(churn::rows(&ev, merges))
}

/// churn: its table, or with `--json` its rows; `--check` prints only a trip, and exits 1 on one.
fn churn_op(c: &Call) -> Result<i32, Fail> {
    flags_only(
        c,
        &[
            &CHURN[..],
            &["--now", "--days", "--run-days", "--json", "--check"],
        ]
        .concat(),
    )?;
    let (t, days, k) = (
        whole::<i64>(c, "--now")?,
        whole::<i64>(c, "--days")?,
        whole::<usize>(c, "--run-days")?,
    );
    let check = c.flag("--check").is_some();
    let Some(ch) = churn_in(c)? else {
        crate::bench::stream::err_line("churn: the chain event log cannot be read");
        return Ok(if check { 2 } else { 1 });
    };
    let rows = churn::table_rows(&ch, t, days);
    if check {
        return match churn::check(&rows, k) {
            None => Ok(0),
            Some(trip) => print(&trip).map(|()| 1),
        };
    }
    let out = match c.flag("--json") {
        Some(_) => rows.iter().map(|r| r.to_json() + "\n").collect(),
        None => churn::table(&rows),
    };
    print(&out).map(|()| 0)
}

/// inflow: the census over the chain event log and the board feed, as a table or with `--json`.
fn inflow_op(c: &Call) -> Result<(), Fail> {
    flags_only(
        c,
        &[
            "--ingest",
            "--board",
            "--project",
            "--days",
            "--now",
            "--json",
        ],
    )?;
    let (days, now) = (whole::<i64>(c, "--days")?, whole::<i64>(c, "--now")?);
    let project = need(c, "--project")?;
    let feed = board::values(Path::new(need(c, "--board")?)).map_err(Fail::Read)?;
    let Some(rows) = feed
        .iter()
        .find(|v| matches!(v.at("rows"), json::Value::Arr(_)))
    else {
        return Err(Fail::Read("inflow: the board feed cannot be read".into()));
    };
    let ev = events::read(Path::new(need(c, "--ingest")?), project).map_err(Fail::Read)?;
    let input = inflow::Input {
        events: &ev,
        rows: rows.at("rows").items(),
        project,
        days,
        now,
    };
    let census = inflow::census(&input).map_err(Fail::Read)?;
    match c.flag("--json") {
        Some(_) => print(&(census.to_pretty() + "\n")),
        None => print(&inflow::table(&census)),
    }
}

#[cfg(test)]
mod tests {
    use fleet_base::call::EX_USAGE;
    use fleet_base::test_util::{write, Scratch};

    fn run_args(a: &[&str]) -> i32 {
        super::super::run(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn inflow_needs_a_board_feed_with_rows_and_a_readable_log() {
        let s = Scratch::new("bench-cli-inflow");
        write(&s.0.join("log"), "");
        write(&s.0.join("feed"), "{\"rows\":[]}\n");
        write(&s.0.join("none"), "");
        write(&s.0.join("bad"), "{");
        let p = |f: &str| s.0.join(f).display().to_string();
        let call = |log: &str, feed: &str, more: &[&str]| {
            let mut a = vec!["inflow", "--ingest", log, "--board", feed, "--project", "g"];
            a.extend(["--days", "3", "--now", "1765022400"]);
            a.extend_from_slice(more);
            run_args(&a)
        };
        assert_eq!(call(&p("log"), &p("feed"), &[]), 0);
        assert_eq!(call(&p("log"), &p("feed"), &["--json"]), 0);
        assert_eq!(call(&p("log"), &p("none"), &[]), 1, "no feed");
        assert_eq!(
            call(&p("log"), &p("bad"), &[]),
            1,
            "a feed that is not JSON"
        );
        assert_eq!(call(&p("nolog"), &p("feed"), &[]), 1, "no log");
        assert_eq!(call(&p("log"), &p("feed"), &["--keep", "x"]), EX_USAGE);
        assert_eq!(run_args(&["inflow", "--days", "3"]), EX_USAGE);
    }
}
