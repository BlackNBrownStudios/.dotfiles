//! The finding ops cli.rs documents (`finding-limits`, `finding-facts`, `finding-rows`,
//! `finding-stamp`, `finding-blind`, `findings-open`, `loop-episodes`), over findings.rs.

use super::{
    flags_only, need, print_lines, stdin_value, stdin_values, text_of, values_of, whole, Fail,
};
use crate::bench::findings;
use crate::call::Call;
use crate::json;
use std::path::Path;

/// The finding op `c` names, run; false for an op that is not one.
pub(super) fn op(c: &Call) -> Result<bool, Fail> {
    match c.op.as_str() {
        "finding-limits" => op_limits(c)?,
        "finding-facts" => op_facts(c)?,
        "finding-rows" => op_rows(c)?,
        "finding-stamp" => op_stamp(c)?,
        "finding-blind" => op_blind(c)?,
        "findings-open" => op_open(c)?,
        "loop-episodes" => op_loop(c)?,
        _ => return Ok(false),
    }
    Ok(true)
}

fn limits_of(c: &Call) -> Result<findings::Limits, Fail> {
    findings::Limits::parse(need(c, "--limits")?).map_err(Fail::Read)
}

/// The finding_* bars over the kpi-thresholds file `--kpi` names: its bars with their live kpi.<name>
/// overrides laid in (settings' kpi_lines), over findings::DEFAULTS. An unreadable file is no
/// override; a settings layer that cannot be read is said and is none, as the bash pipe it replaced
/// went on with `{}`.
fn kpi_limits_of(c: &Call) -> Result<json::Value, Fail> {
    let file = Path::new(need(c, "--kpi")?);
    let kpi = if std::fs::File::open(file).is_err() {
        String::new()
    } else {
        crate::front::settings()
            .and_then(|s| s.kpi_lines(file))
            .unwrap_or_else(|e| {
                agent_core::settings::say("fleet-bench", &e);
                String::new()
            })
    };
    Ok(findings::kpi_limits(&kpi))
}

/// finding-limits: the finding_* bars, one object.
fn op_limits(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--kpi"])?;
    print_lines(&[kpi_limits_of(c)?])
}

fn op_facts(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--now", "--every", "--prom", "--merges", "--progress"])?;
    let (t, every) = (whole::<i64>(c, "--now")?, whole::<i64>(c, "--every")?);
    let merges = text_of(Some(need(c, "--merges")?))?;
    let (prom, progress) = (
        values_of(c, "--prom")?,
        text_of(Some(need(c, "--progress")?))?,
    );
    // parsed row by row and dropped unless live: a day of samples is tens of thousands of rows
    let rows = json::stream(&progress).map(|r| {
        r.map(|(v, _)| v)
            .map_err(|_| "--progress: not JSON".to_string())
    });
    let f = findings::facts(t, every as f64, prom, &merges, rows).map_err(Fail::Read)?;
    print_lines(&[f])
}

fn op_rows(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--limits", "--required"])?;
    let req = json::parse(need(c, "--required")?)
        .ok_or("finding-rows: --required is not JSON".to_string())?;
    let l = limits_of(c)?;
    print_lines(&findings::rows(&stdin_value()?, &l, &req))
}

fn op_stamp(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--now", "--limits", "--prior"])?;
    let (t, l) = (whole::<i64>(c, "--now")?, limits_of(c)?);
    let prior = values_of(c, "--prior")?;
    let rows = stdin_values()?;
    print_lines(&findings::stamp(rows, &prior, t, &l))
}

fn op_blind(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--scope", "--source", "--conclusion"])?;
    let (scope, source) = (need(c, "--scope")?, need(c, "--source")?);
    print_lines(&[findings::blind(scope, source, need(c, "--conclusion")?)])
}

fn op_open(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--now", "--limits", "--store", "--pass"])?;
    let t = whole::<i64>(c, "--now")?;
    // findings.last as `$((t - ${last:-0}))` read it: missing or no number is never
    let last = std::fs::read_to_string(need(c, "--pass")?).ok();
    let last = last.and_then(|s| s.trim().parse().ok()).unwrap_or(0);
    let store = values_of(c, "--store")?;
    print_lines(&findings::open(&store, t, last, &limits_of(c)?))
}

fn op_loop(c: &Call) -> Result<(), Fail> {
    flags_only(
        c,
        &["--now", "--since", "--kpi", "--findings", "--responses"],
    )?;
    let (t, since) = (whole::<i64>(c, "--now")?, whole::<i64>(c, "--since")?);
    let (f, r) = (values_of(c, "--findings")?, values_of(c, "--responses")?);
    let l = findings::Limits::of(&kpi_limits_of(c)?).map_err(Fail::Read)?;
    let eps = findings::loop_episodes(&f, &r, t, since, &l).map_err(Fail::Read)?;
    print_lines(&eps)
}

#[cfg(test)]
mod tests {
    use crate::call::EX_USAGE;
    use crate::test_util::{write, Scratch};

    fn run_args(a: &[&str]) -> i32 {
        super::super::run(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_finding_op_without_its_flags_is_a_usage_error() {
        assert_eq!(run_args(&["finding-blind", "--scope", "s"]), EX_USAGE);
        assert_eq!(run_args(&["finding-rows", "--required", "[]"]), EX_USAGE);
        assert_eq!(run_args(&["finding-stamp", "--now", "x"]), EX_USAGE);
        assert_eq!(
            run_args(&["findings-open", "--now", "1", "--extra", "1"]),
            EX_USAGE
        );
        assert_eq!(run_args(&["loop-episodes", "--now", "1"]), EX_USAGE);
        assert_eq!(run_args(&["finding-limits", "--defaults", "{}"]), EX_USAGE);
        let blind = ["finding-blind", "--scope", "s", "--source", "x"];
        assert_eq!(run_args(&[&blind[..], &["--conclusion", "c"]].concat()), 0);
    }

    #[test]
    fn a_bad_file_exits_1_and_a_missing_kpi_file_is_no_override() {
        let s = Scratch::new("bench-cli-findings");
        write(&s.0.join("bad.jsonl"), "{\"epoch\":\n");
        let bad = s.0.join("bad.jsonl").display().to_string();
        let lim = r#"{"finding_clear_min":60}"#;
        let open = ["findings-open", "--now", "1", "--limits", lim];
        let files = ["--store", &bad, "--pass", &bad];
        assert_eq!(
            run_args(&[&open[..], &files].concat()),
            1,
            "a limits object short of a bar"
        );
        let missing = s.0.join("none").display().to_string();
        assert_eq!(
            run_args(&["finding-limits", "--kpi", &missing]),
            0,
            "no file is no override"
        );
        let head = [
            "loop-episodes",
            "--now",
            "1",
            "--since",
            "0",
            "--kpi",
            &missing,
        ];
        let none = ["--findings", &missing, "--responses", &missing];
        assert_eq!(
            run_args(&[&head[..], &none].concat()),
            1,
            "an unreadable store fails"
        );
    }
}
