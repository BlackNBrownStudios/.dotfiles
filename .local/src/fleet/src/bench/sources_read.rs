//! What source_attr reads (`fleet-bench store source-attr`; sources.rs scores it): every
//! claude-acct source, the holds a provider refusal set, the window's points, first samples and
//! list dollars from VictoriaMetrics (Prometheus keeps about 2 days and the landed counts cover the
//! whole window), and the done queue items. Every read runs at once; one that fails reads null in
//! the object, never empty. The done items go through the run's read cache (core.sh bench_read's
//! files, `read_cached`), so a bash section that asks the same command line after gets this answer.

use super::{board, own_reads, sources};
use agent_core::files::with_suffix;
use fleet_base::clock;
use fleet_base::json::{self, Value};
use std::fs::{self, File};
use std::path::Path;
use std::process::{Command, Stdio};

/// The settings and commands source_attr reads with.
pub struct Reads<'a> {
    pub now: i64,
    /// BENCH_QUEUE_DAYS, the window.
    pub days: i64,
    /// BENCH_POINTS_STEP_MIN: the minutes between the samples a rise is summed over.
    pub step: i64,
    /// BENCH_SOURCES_CMD, BENCH_HOLDS_CMD and BENCH_DONE_ITEMS_CMD, words split on blanks.
    pub sources_cmd: &'a str,
    pub holds_cmd: &'a str,
    pub items_cmd: &'a str,
    /// CC_VM_URL; `None` when it is unset or the run replays BENCH_PROM_TSV, so no point is read.
    pub vm: Option<&'a str>,
    pub harnesses: &'a Path,
    pub outcomes_dir: &'a Path,
    /// BENCH_READ_CACHE, when the run has one.
    pub cache: Option<&'a Path>,
}

/// source_attr's object: the reads, then sources.rs's report over them.
pub fn attr(r: &Reads) -> Result<Value, String> {
    let (t, days, step) = (r.now, r.days, r.step);
    let pts_q = format!(
        "sum by (account) (sum_over_time((clamp_min(max by (account) (claude_account_week_used_percent) - max by (account) (claude_account_week_used_percent offset {step}m), 0))[{days}d:{step}m]))"
    );
    // the earliest sample each account has in the window: a series younger than the window sums fewer days of rises
    let first_q =
        format!("min by (account) (tfirst_over_time(claude_account_week_used_percent[{days}d]))");
    let usd_q =
        format!("sum by (user_email) (increase(claude_code_cost_usage_USD_total[{days}d]))");
    let mut items_argv = words(r.items_cmd);
    items_argv.extend(["--since".into(), clock::local_day(t - days * 86400)]);
    let (rows, pts, first, usd, holds, (items_rc, items_text)) = std::thread::scope(|s| {
        let rows = s.spawn(|| ok_text(&words(r.sources_cmd)));
        let pts = s.spawn(|| vm_map(r.vm, "account", &pts_q, t));
        let first = s.spawn(|| vm_map(r.vm, "account", &first_q, t));
        let usd = s.spawn(|| vm_map(r.vm, "user_email", &usd_q, t));
        let holds = s.spawn(|| ok_text(&words(r.holds_cmd)));
        let items = s.spawn(|| read_cached(r.cache, &items_argv));
        let read = "a source read panicked";
        (
            rows.join().expect(read),
            pts.join().expect(read),
            first.join().expect(read),
            usd.join().expect(read),
            holds.join().expect(read),
            items.join().expect(read),
        )
    });
    let rows = rows.and_then(|t| sources::arrays(&t));
    // the outcome store the jq read through outcomes_newest: a store it could not read left none
    let outcomes = crate::outcomes::files(r.outcomes_dir)
        .and_then(|f| crate::outcomes::newest(&f, None))
        .unwrap_or_default();
    let i = sources::Inputs {
        now: t,
        days,
        step,
        holds: if rows.is_some() {
            holds.and_then(|t| sources::object(&t))
        } else {
            None
        },
        rows,
        pts,
        first,
        usd,
        harnesses: sources::harnesses(r.harnesses),
        outcomes,
        items: (items_rc == 0)
            .then(|| board::values_in(&items_text, r.items_cmd))
            .transpose()?,
    };
    sources::report(&i)
}

/// A BENCH_*_CMD's words, split on blanks as bash splits the unquoted variable: the words bash
/// ran, and so the read cache's key.
pub(crate) fn words(cmd: &str) -> Vec<String> {
    cmd.split_whitespace().map(String::from).collect()
}

/// The command's exit status (127 when it cannot start, as bash's) and stdout, stdin and stderr
/// closed as par_go and no_stderr ran it. Words that name a read of this crate's own tools
/// (own_reads.rs) are that read, made here, and what it says of a failure goes to this stderr.
pub(crate) fn run(words: &[String]) -> (i32, String) {
    if let Some(answer) = own_reads::run(words) {
        return answer;
    }
    let Some((prog, args)) = words.split_first() else {
        return (127, String::new());
    };
    fleet_base::code_and_out(
        Command::new(prog)
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    )
}

/// The command's stdout when it exits 0, else none: a read par_failed would name.
pub(crate) fn ok_text(argv: &[String]) -> Option<String> {
    let (rc, out) = run(argv);
    (rc == 0).then_some(out)
}

/// core.sh bench_read without --once: under a read cache each distinct command line runs once
/// (`read.<sha1 of each word and a NUL>` with `.out`, `.ok`, `.rc` and `.lock` beside it, the
/// lock held over the run and the read), keyed by the words as bash wrote them, `queue_view` and
/// all, so bash's bench_read of the same line finds it; a failed read is not kept, so the next caller runs it
/// again; with none the command just runs. A cache it cannot lock reads as a failure, as bash's.
pub(crate) fn read_cached(cache: Option<&Path>, argv: &[String]) -> (i32, String) {
    let Some(dir) = cache else {
        return run(argv);
    };
    read_keyed(dir, argv, argv)
}

/// [`read_cached`] of `argv` in the files bash keeps for the command line `line`.
pub(crate) fn read_keyed(dir: &Path, line: &[String], argv: &[String]) -> (i32, String) {
    let mut key = Vec::new();
    for w in line {
        key.extend_from_slice(w.as_bytes());
        key.push(0);
    }
    let f = dir.join(format!("read.{}", fleet_base::sha1::hex(&key)));
    let Ok(lock) = File::create(with_suffix(&f, ".lock")) else {
        return (1, String::new());
    };
    if lock.lock().is_err() {
        return (1, String::new());
    }
    let (out, ok, rcf) = (
        with_suffix(&f, ".out"),
        with_suffix(&f, ".ok"),
        with_suffix(&f, ".rc"),
    );
    let mut rc = 0;
    if !ok.exists() {
        let (code, text) = run(argv);
        rc = code;
        let kept = agent_core::files::report_write(&out, fs::write(&out, &text));
        if !kept {
            return (rc, text);
        }
        if rc == 0 {
            agent_core::files::report_write(&ok, fs::write(&ok, ""));
            let _ = fs::remove_file(&rcf);
        } else {
            agent_core::files::report_write(&rcf, fs::write(&rcf, format!("{rc}\n")));
        }
    }
    (rc, fs::read_to_string(&out).unwrap_or_default())
}

/// core.sh vm_map: an instant query of VictoriaMetrics at `t` ([`agent_core::prom::api`], the reader
/// prom.sh's vm_q wraps) as `{<label>: value}`, a series with no such label under `-`; none when the
/// endpoint is unset, does not answer success, or answers a value that is no number.
pub(crate) fn vm_map(base: Option<&str>, label: &str, q: &str, t: i64) -> Option<Value> {
    let base = base.filter(|b| !b.is_empty())?;
    let t = t.to_string();
    let body = agent_core::prom::api(base, "query", &[("query", q), ("time", &t)]).ok()?;
    vm_object(&body, label)
}

/// vm_map's jq over one answer: `[.data.result[] | {key: (.metric[$l] // "-"), value: (.value[1]
/// | tonumber)}] | from_entries`, after the reader's `.status == "success"`.
fn vm_object(text: &str, label: &str) -> Option<Value> {
    let v = json::parse(text)?;
    if v.at("status").as_str() != Some("success") {
        return None;
    }
    let Value::Arr(result) = v.at("data").at("result") else {
        return None;
    };
    let mut o = Value::Obj(Vec::new());
    for r in result {
        let l = r.at("metric").at(label);
        let key = if l.truthy() { l.text() } else { "-".into() };
        let n = match &r.at("value").items().get(1)? {
            Value::Str(s) => s.trim().parse::<f64>().ok()?,
            n => n.as_f64()?,
        };
        // jq prints a NaN as null
        o.put(
            &key,
            if n.is_finite() {
                Value::Num(n)
            } else {
                Value::Null
            },
        );
    }
    Some(o)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;

    #[test]
    fn a_vm_answer_reads_as_its_label_map_and_anything_else_as_none() {
        let ok = r#"{"status":"success","data":{"result":[{"metric":{"account":"main"},"value":[1,"10.5"]},{"metric":{},"value":[1,"2"]},{"metric":{"account":"main"},"value":[1,"3"]}]}}"#;
        assert_eq!(
            vm_object(ok, "account").unwrap().to_json(),
            r#"{"main":3,"-":2}"#,
            "a repeated key keeps its last value, as from_entries; no label is -"
        );
        let nan = r#"{"status":"success","data":{"result":[{"metric":{"account":"a"},"value":[1,"NaN"]}]}}"#;
        assert_eq!(
            vm_object(nan, "account").unwrap().to_json(),
            r#"{"a":null}"#
        );
        for bad in [
            r#"{"status":"error","data":{"result":[]}}"#,
            r#"{"status":"success","data":{}}"#,
            r#"{"status":"success","data":{"result":[{"metric":{},"value":[1,"x"]}]}}"#,
            "not json",
        ] {
            assert!(vm_object(bad, "account").is_none(), "{bad}");
        }
        assert!(vm_map(None, "account", "q", 1).is_none(), "no endpoint");
        assert!(vm_map(Some(""), "account", "q", 1).is_none());
    }

    #[test]
    fn a_cached_read_runs_once_and_a_failed_one_runs_again() {
        let s = Scratch::new("bench-sources-read");
        let n = s.0.join("n");
        let argv = |rc: i32| -> Vec<String> {
            vec![
                "sh".into(),
                "-c".into(),
                format!("echo x >> {}; echo out; exit {rc}", n.display()),
            ]
        };
        let runs = || fs::read_to_string(&n).unwrap_or_default().lines().count();
        assert_eq!(read_cached(Some(&s.0), &argv(0)), (0, "out\n".into()));
        assert_eq!(read_cached(Some(&s.0), &argv(0)), (0, "out\n".into()));
        assert_eq!(runs(), 1, "the second caller got the first answer");
        assert_eq!(read_cached(Some(&s.0), &argv(3)), (3, "out\n".into()));
        assert_eq!(read_cached(Some(&s.0), &argv(3)).0, 3);
        assert_eq!(runs(), 3, "a failed read is not kept");
        assert_eq!(read_cached(None, &argv(0)).0, 0);
        assert_eq!(runs(), 4, "with no cache the command just runs");
        // bash's key: sha1 over each word and a NUL
        let key = fleet_base::sha1::hex(format!("sh\0-c\0{}\0", argv(0)[2]).as_bytes());
        assert!(s.0.join(format!("read.{key}.ok")).exists());
        // a queue_view line keys as bash wrote it: the answer bash's bench_read cached is read,
        // and nothing runs
        let key = fleet_base::sha1::hex(b"queue_view\0--state\0done\0");
        let f = s.0.join(format!("read.{key}"));
        fs::write(with_suffix(&f, ".out"), "seeded\n").unwrap();
        fs::write(with_suffix(&f, ".ok"), "").unwrap();
        let qv: Vec<String> = ["queue_view", "--state", "done"].map(String::from).into();
        assert_eq!(read_cached(Some(&s.0), &qv), (0, "seeded\n".into()));
        assert_eq!(run(&[]).0, 127);
        assert_eq!(run(&["/no/such/cmd".into()]).0, 127);
    }

    #[test]
    fn a_failed_source_list_leaves_the_rest_null_and_bad_items_fail_the_object() {
        let s = Scratch::new("bench-sources-attr");
        let r = |items_cmd: &str| {
            attr(&Reads {
                now: 1_800_000_000,
                days: 28,
                step: 15,
                sources_cmd: "false",
                holds_cmd: "echo {}",
                items_cmd,
                vm: None,
                harnesses: Path::new("/no/such"),
                outcomes_dir: &s.0,
                cache: None,
            })
        };
        let read = |items_cmd: &str| r(items_cmd).unwrap().at("read").to_json();
        assert_eq!(
            read("true"),
            r#"{"sources":false,"points":false,"points_start":false,"usd":false,"holds":false,"items":true}"#
        );
        assert_eq!(
            read("false"),
            r#"{"sources":false,"points":false,"points_start":false,"usd":false,"holds":false,"items":false}"#
        );
        assert!(r("echo {").is_err(), "done items that are not JSON");
    }
}
