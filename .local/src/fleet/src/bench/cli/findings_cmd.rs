//! The finding ops cli.rs documents (`finding-limits`, `findings-run`, `loop-episodes`), over
//! findings.rs.

use super::{flags_only, need, print_lines, text_of, values_of, whole, Fail};
use crate::bench::{findings, verbs};
use crate::call::Call;
use crate::json;
use std::path::Path;

/// The finding op `c` names, run; false for an op that is not one.
pub(super) fn op(c: &Call) -> Result<bool, Fail> {
    match c.op.as_str() {
        "finding-limits" => op_limits(c)?,
        "findings-run" => op_run(c)?,
        "loop-episodes" => op_loop(c)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// The finding_* bars over the kpi-thresholds file `--kpi` names (verbs::kpi_limits_at).
fn kpi_limits_of(c: &Call) -> Result<json::Value, Fail> {
    Ok(verbs::kpi_limits_at(Path::new(need(c, "--kpi")?)))
}

/// finding-limits: the finding_* bars, one object.
fn op_limits(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--kpi"])?;
    print_lines(&[kpi_limits_of(c)?])
}

/// findings-run: one evaluation of the rules, appended to the store. An evaluation that failed or
/// read no Prometheus snapshot is said on stderr and records no pass, because no rows is what a
/// healthy pass looks like: past the clear window the store reads as not current. Exit 0 either
/// way: it never fails the sample that calls it.
fn op_run(c: &Call) -> Result<(), Fail> {
    flags_only(
        c,
        &[
            "--now",
            "--dir",
            "--kpi",
            "--every",
            "--required",
            "--prom",
            "--merges",
            "--progress",
        ],
    )?;
    let (t, every) = (whole::<i64>(c, "--now")?, whole::<i64>(c, "--every")?);
    let required = json::parse(need(c, "--required")?)
        .ok_or("findings-run: --required is not JSON".to_string())?;
    let dir = Path::new(need(c, "--dir")?);
    let evaluated = findings::Limits::of(&kpi_limits_of(c)?).and_then(|l| {
        let prior = values_of_or_none(&dir.join("findings.jsonl"))?;
        Ok((l, prior))
    });
    let (l, prior) = match evaluated {
        Ok(x) => x,
        Err(e) => {
            agent_core::settings::say("fleet-bench", &e);
            return Ok(());
        }
    };
    let facts = || -> Result<_, String> {
        let merges = text_of(Some(need(c, "--merges")?)).map_err(|_| "--merges unreadable")?;
        let progress =
            text_of(Some(need(c, "--progress")?)).map_err(|_| "--progress unreadable")?;
        let prom = values_of(c, "--prom").map_err(|_| "--prom unreadable")?;
        // parsed row by row and dropped unless live: a day of samples is tens of thousands of rows
        let rows = json::stream(&progress).map(|r| {
            r.map(|(v, _)| v)
                .map_err(|_| "--progress: not JSON".to_string())
        });
        findings::facts(t, every as f64, prom, &merges, rows)
    };
    let f = match facts() {
        Ok(f) => f,
        Err(e) => {
            say(&e);
            return Ok(());
        }
    };
    let read = say_unread(&f, &required);
    let rows = findings::stamp(findings::rows(&f, &l), &prior, t, &l);
    if let Err(e) = record(dir, &rows, read.then_some(t)) {
        say(&format!("{}: {e}", dir.display()));
    }
    Ok(())
}

fn say(m: &str) {
    agent_core::settings::say("fleet-bench", &format!("findings: {m}"));
}

/// Says on stderr which rules an unread source turned off; whether Prometheus was read at all.
fn say_unread(f: &json::Value, required: &json::Value) -> bool {
    let read = findings::prom_read(f);
    if !read {
        say("prometheus unreadable, so starved and host-overload are off");
    }
    for r in findings::missing(f, required) {
        say(&format!(
            "{r} is missing, so the rules that read it are off"
        ));
    }
    let unread: Vec<String> = f
        .at("unfetched")
        .items()
        .iter()
        .map(json::Value::text)
        .collect();
    if !unread.is_empty() {
        say(&format!(
            "merges unread for {}, so throughput-drop is off there",
            unread.join(", ")
        ));
    }
    read
}

/// Appends the rows firing to the store, and the pass's time when it was one.
fn record(dir: &Path, rows: &[json::Value], pass: Option<i64>) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let text: String = rows.iter().map(|r| r.to_json() + "\n").collect();
    agent_core::files::append(&dir.join("findings.jsonl"), &text)?;
    pass.map_or(Ok(()), |t| {
        std::fs::write(dir.join("findings.last"), format!("{t}\n"))
    })
}

/// The values of a store file; one that is missing or empty holds none.
fn values_of_or_none(f: &Path) -> Result<Vec<json::Value>, String> {
    verbs::stored(f)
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
        assert_eq!(run_args(&["findings-run", "--now", "x"]), EX_USAGE);
        assert_eq!(run_args(&["loop-episodes", "--now", "1"]), EX_USAGE);
        assert_eq!(run_args(&["finding-limits", "--defaults", "{}"]), EX_USAGE);
    }

    #[test]
    fn a_pass_records_itself_only_when_prometheus_was_read() {
        let s = Scratch::new("bench-cli-findings-run");
        let p = |n: &str| s.0.join(n).display().to_string();
        write(&s.0.join("prom"), "{}\n{}\n{}\n");
        write(&s.0.join("dark"), "null\nnull\nnull\n");
        write(&s.0.join("merges"), "");
        write(&s.0.join("progress"), "");
        let dir = p("bench");
        let args = [
            "findings-run",
            "--now",
            "1793160000",
            "--dir",
            &dir,
            "--kpi",
            &p("none"),
            "--every",
            "600",
            "--required",
            "[]",
            "--prom",
            &p("prom"),
            "--merges",
            &p("merges"),
            "--progress",
            &p("progress"),
        ];
        assert_eq!(run_args(&args), 0);
        let last = std::fs::read_to_string(s.0.join("bench/findings.last")).unwrap();
        assert_eq!(last, "1793160000\n");
        // no snapshot read, or a snapshot file that is not there: the sample is not failed, and
        // the pass before stays the last one
        for unread in ["dark", "nope"] {
            let args = args.map(|a| match a {
                "1793160000" => "1793160600".to_string(),
                a if a == p("prom") => p(unread),
                a => a.to_string(),
            });
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            assert_eq!(run_args(&args), 0);
            let last = std::fs::read_to_string(s.0.join("bench/findings.last")).unwrap();
            assert_eq!(last, "1793160000\n", "{unread}");
        }
    }

    #[test]
    fn a_bad_store_exits_1_and_a_missing_kpi_file_is_no_override() {
        let s = Scratch::new("bench-cli-findings");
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
