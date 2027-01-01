//! Job items (`mode: job`, plan P233): a queued item whose `run:` is an agentctl runner starts through
//! `agentctl start` with no model session, and closes on the outcome word of the run it started.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! start-jobs [--dry 1]                 start every queued job item no hold stops, unless dispatch is held (pass.sh)
//! start-job-item [--dry 1] SLUG FLAGS   `start --item` on a job item; FLAGS are the session flags it was given, refused: exit 2, 1 not queued, 7 held (startrun.rs)
//! reap-jobs --grace S < active items    close each running job item whose runner has a finished run since its start (settle.sh)

use super::op::{int, Ops};
use super::startrows::{job_fail_item, JobFix};
use super::sys::{self, TOOL};
use super::{key_text, shell_text, verbs};
use crate::ask::sys::{run, Opt};
use fleet_base::call::{say, Call};
use fleet_base::clock;
use fleet_base::json::{self, Value};
use fleet_store::proof;
use fleet_store::queue::admitops::conf_dir;
use fleet_store::queue::settleafter::job_fix;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

pub(crate) const OPS: &Ops = &[
    ("start-jobs", &["--dry"], 0, |c| {
        // The dispatch stage's hold starts nothing.
        if !verbs::held("dispatch") {
            let queued = sys::queue_items(&["list", "--json", "--state", "queued,held"]);
            for it in queued.unwrap_or_default() {
                if *it.at("hold") == Value::Null && key_text(&it, "mode") == "job" {
                    start_job(&it, dry(c));
                }
            }
        }
        Ok(0)
    }),
    ("start-job-item", &["--dry"], 2, |c| {
        let slug = c.word(0, "the item's slug")?;
        let flagged = c.words.get(1).is_some_and(|w| !w.is_empty());
        Ok(start_job_item(slug, flagged, dry(c)))
    }),
    ("reap-jobs", &["--grace"], 0, |c| {
        let grace = int(c, "--grace")?;
        for it in json::slurp(&c.stdin_text()?, "reap-jobs")? {
            if key_text(&it, "state") == "running" && key_text(&it, "mode") == "job" {
                reap_job(&it, grace);
            }
        }
        Ok(0)
    }),
];

/// `--dry 1`: a dry run says what it would do and changes nothing.
fn dry(c: &Call) -> bool {
    c.flag("--dry") == Some("1")
}

/// The runner a job item runs and its arguments: the words of its `run:`.
fn run_words(it: &Value) -> Vec<String> {
    let line = key_text(it, "run");
    line.split_whitespace().map(str::to_string).collect()
}

fn runner_conf(name: &str) -> PathBuf {
    conf_dir().join(format!("{name}.conf"))
}

/// A name agentctl takes: lower-case letters, digits and dashes, no dash first.
fn runner_name(s: &str) -> bool {
    sys::harness_word(s) && !s.starts_with('-')
}

/// A run of the runner is in flight: `agentctl busy`, the rule its own start with arguments waits on
/// (active, starting, or stopping before its stop report ran; ar-12166).
fn unit_live(name: &str) -> bool {
    run(&["agentctl", "busy", name], &Opt::quiet()).ok()
}

/// The systemd unit agentctl runs runner `name` in.
pub(crate) fn runner_unit(name: &str) -> String {
    format!("agentctl@{name}.service")
}

/// Close a job item in state `from` with its words; the note is what a reader sees first. False when
/// the item had already moved.
fn close(slug: &str, status: &str, note: &str, from: &str, runner: &str) -> bool {
    sys::queue(&["set", slug, &format!("note={note}")]).run();
    // as reap does, so a pass run by hand in a session still closes a failed job item (ar-11254)
    let moved = sys::queue(&["move", slug, "done", "--status", status, "--if", from])
        .env("AGENT_QUEUE_BY", "fleet-dispatch-reap")
        .run();
    if moved.rc == 0 {
        sys::logline(&format!(
            "reaped job {runner}: queue item {slug} {from} -> done ({note})"
        ));
    }
    moved.rc == 0
}

/// Start one queued job item. It starts, or waits for the next pass with the reason said; one whose
/// `run:` can never start (no runner by that name) closes failed.
fn start_job(it: &Value, dry: bool) {
    let slug = shell_text(it.at("slug"));
    let words = run_words(it);
    let name = words.first().map_or("", String::as_str);
    let args = words.get(1..).unwrap_or(&[]);
    let conf = runner_conf(name);
    if !runner_name(name) || !conf.is_file() {
        let why = format!("run: \"{}\" names no agentctl runner", key_text(it, "run"));
        if dry {
            return say(TOOL, &format!("would close job {slug} failed: {why}"));
        }
        let note = format!("{why} ({} is missing)", conf.display());
        close(&slug, "failed", &note, "queued", name);
        return;
    }
    let argv = args.join(" ");
    if dry {
        return say(
            TOOL,
            &format!("would start job {slug}: agentctl start {name} -- {argv}"),
        );
    }
    // A runner mid-run is a wait, decided before the claim: a claimed item's ledger window opens at
    // the claim, so it would never see the run in flight, and each pass would flip it running and
    // back (events, board marks).
    if unit_live(name) {
        return say(
            TOOL,
            &format!("job {slug}: {name} is running, so it stays queued"),
        );
    }
    claim_and_start(it, &slug, name, args);
}

/// The claim, then the runner's start; a start agentctl refuses puts the item back as it was.
fn claim_and_start(it: &Value, slug: &str, name: &str, args: &[String]) {
    // The claim is the one start: a second pass or a hand start finds it running and stops. The move
    // strips its hold: tags (a requeue would hold it behind its own claim); a refused start puts them back.
    let claim = sys::queue(&["move", slug, "running", "--if", "queued"]).run();
    if claim.rc != 0 {
        return say(
            TOOL,
            &format!("job {slug}: no longer queued, another start took it"),
        );
    }
    let mut start = vec!["agentctl", "start", name, "--no-block", "--"];
    start.extend(args.iter().map(String::as_str));
    let kept = Opt {
        capture_err: true,
        ..Opt::default()
    };
    let r = run(&start, &kept);
    if r.ok() {
        let argv: String = args.iter().map(|a| format!(" {a}")).collect();
        sys::logline(&format!(
            "job {slug}: agentctl start {name}{argv} (no model session)"
        ));
        println!("started job {slug}: {name}");
        return;
    }
    // A runner already running, or holding an earlier start's arguments, is a wait: the item goes back as it was.
    sys::queue(&[
        "move", slug, "queued", "--cause", "deferred", "--if", "running",
    ])
    .run();
    let tags = key_text(it, "tags");
    if !tags.is_empty() {
        sys::queue(&["set", slug, &format!("tags={tags}")]).run();
    }
    let said = format!("{}{}", r.out, r.err);
    let said = said.trim_end_matches('\n').replace('\n', " ");
    say(
        TOOL,
        &format!("job {slug}: agentctl start {name} did not start it, so it stays queued: {said}"),
    );
    sys::logline(&format!(
        "job {slug}: agentctl start {name} refused, stays queued: {said}"
    ));
}

/// `start --item` on a job item, the hand path of start-jobs under the same holds. A job item runs an
/// agentctl runner, no session: no lane pick, worktree or harness, so a flag that picks one is refused.
pub(super) fn start_job_item(slug: &str, flagged: bool, dry: bool) -> i32 {
    let refuse = |rc: i32, why: String| {
        say(TOOL, &format!("start: {why}"));
        rc
    };
    if flagged {
        return refuse(2, format!("{slug} is a job item: --harness, --model, --host, --row and --session do not apply"));
    }
    let Some(it) = sys::show(slug) else {
        return refuse(2, format!("no queue item: {slug}"));
    };
    let state = key_text(&it, "state");
    if state != "queued" {
        return refuse(1, format!("{slug} is {state}, not queued"));
    }
    let hold = key_text(&it, "hold");
    if !hold.is_empty() {
        // 7, as a session item's hold (startrun.rs load_item).
        return refuse(
            7,
            format!("{slug} waits on {hold}; it starts once that clears"),
        );
    }
    start_job(&it, dry);
    0
}

/// A runner's finished run, from the ledger agentctl appends to when a run stops.
struct Run {
    /// Its outcome word, NONE when it declared none.
    word: String,
    /// Its byte ranges in agentctl's appended stdout and stderr logs.
    out: (u64, u64),
    err: (u64, u64),
    /// When it finished, epoch seconds; None when the line has no readable finish.
    finished: Option<i64>,
}

/// The first finished run of `runner` in `ledger` that started at or after `since`.
fn finished_run(ledger: &str, runner: &str, since: i64) -> Option<Run> {
    let r = ledger.lines().filter_map(json::parse).find(|r| {
        *r.at("name") == Value::Str(runner.into())
            && r.at("started").as_f64().unwrap_or(0.0) >= since as f64
    })?;
    let at = |key: &str, i: usize| {
        let n = r.at(key).items().get(i).and_then(Value::as_f64);
        n.unwrap_or(0.0) as u64
    };
    let word = key_text(&r, "outcome");
    Some(Run {
        word: if word.is_empty() { "NONE".into() } else { word },
        out: (at("out", 0), at("out", 1)),
        err: (at("err", 0), at("err", 1)),
        finished: r.at("finished").as_f64().map(|f| f as i64),
    })
}

/// The bytes of `file` from `range`'s start up to its end; nothing for an empty range or a file that does not read.
fn slice(file: &Path, range: (u64, u64)) -> Vec<u8> {
    let mut buf = vec![];
    if let Ok(mut f) = std::fs::File::open(file) {
        if range.1 > range.0 && f.seek(SeekFrom::Start(range.0)).is_ok() {
            let _ = f.take(range.1 - range.0).read_to_end(&mut buf);
        }
    }
    buf
}

/// How many of a failed run's last output lines its session item carries, as job_fail_item says.
const OUTPUT_LINES: usize = 40; // mechanism: the length of one brief's quote

/// The last lines of what a run wrote to stdout, then stderr.
fn run_output(dir: &Path, runner: &str, r: &Run) -> String {
    let mut all = slice(&dir.join(format!("{runner}.stdout.log")), r.out);
    all.extend(slice(&dir.join(format!("{runner}.stderr.log")), r.err));
    let text = String::from_utf8_lossy(&all);
    let lines: Vec<&str> = text.trim_end_matches('\n').split('\n').collect();
    lines[lines.len().saturating_sub(OUTPUT_LINES)..].join("\n")
}

/// A failed job of a runner whose conf sets JOB_FAIL=session files one oneshot item from it: the job's
/// own title under its slug and its task, its tags less at:, and the run's output, queued for a session
/// (AGENT_QUEUE_START=0: the pass starts it under its gates). Reap calls it while the job item is still
/// running, before the close, so the close's settle-after finds the -fix and hands it the items waiting
/// --after on the job (settleafter.rs taker, ar-11973). Two guards stand in for the close that used to come
/// first: a run whose fail_filed already names this -fix (an earlier pass filed it and its close did not
/// take) files none again, and a job item no longer running (closed or moved since the list) files none.
/// Why: an After deploy: step runs as a job with no session, and
/// only a failed one needs a model to read why (deploy-step, ar-10195). --repeat: a re-queued job that
/// fails again after its earlier -fix closed ok is a new fault, and a refused add would leave it with
/// no owner (ar-10948). Once the item is filed, `filed_run` (the runner's fail_filed and the run's finish)
/// gets "<finish> <item>", so agentctl liveness leaves that run's FAILED to the item (_fail_filed,
/// ar-2940); a run with no record has none, and its FAILED still pages. True once that record is on file.
fn file_session(
    it: &Value,
    runner: &str,
    ended: &str,
    output: impl FnOnce() -> String,
    filed_run: Option<(PathBuf, i64)>,
) -> bool {
    if !runner_opens_session(runner) {
        return false;
    }
    let JobFix {
        project,
        priority,
        slug,
        tags,
        task,
    } = job_fail_item(it, runner, ended, &output());
    let (fix, from) = (job_fix(&slug), format!("item:{slug}"));
    if filed_run
        .as_ref()
        .is_some_and(|(path, at)| filed_for(path, *at, &fix))
    {
        sys::logline(&format!(
            "reaped job {slug}: failed, its run's session item {fix} is already filed"
        ));
        return true;
    }
    if !still_running(&slug) {
        sys::logline(&format!(
            "reaped job {slug}: no longer running, so no session item is filed for it"
        ));
        return false;
    }
    if let Err(why) = add_fix(&project, &priority, &from, &fix, &tags, &task) {
        sys::logline(&format!(
            "reaped job {slug}: failed, and filing its session item {fix} was refused; file it by hand: {why}"
        ));
        return false;
    }
    sys::logline(&format!(
        "reaped job {slug}: failed, filed {fix} for a session with its output"
    ));
    let recorded =
        filed_run.is_some_and(|(path, at)| std::fs::write(path, format!("{at} {fix}\n")).is_ok());
    if !recorded {
        sys::logline(&format!("reaped job {slug}: no fail_filed recorded for {runner}'s run, so fleet-liveness still pages a FAILED"));
    }
    recorded
}

/// Whether the runner's fail_filed at `path` already gives the run finished at `at` to `fix`.
fn filed_for(path: &Path, at: i64, fix: &str) -> bool {
    std::fs::read_to_string(path).is_ok_and(|t| t.trim_end() == format!("{at} {fix}"))
}

/// Whether the job item `slug` still reads running in the queue: the state reap's list saw may be stale.
fn still_running(slug: &str) -> bool {
    let r = sys::queue_read(&["show", slug, "--json"]);
    r.code == 0 && json::parse(&r.out).is_some_and(|it| key_text(&it, "state") == "running")
}

/// `agent-queue add` of a failed job's session item, queued for the pass to start; Err is its
/// exit and the last line it said when the queue did not take it.
fn add_fix(
    project: &str,
    priority: &str,
    from: &str,
    fix: &str,
    tags: &str,
    task: &str,
) -> Result<(), String> {
    let mut add = vec![
        "add",
        "--repeat",
        "--project",
        project,
        "--priority",
        priority,
    ];
    add.extend(["--from", from, "--slug", fix]);
    if !tags.is_empty() {
        add.extend(["--tags", tags]);
    }
    add.extend(["--", task]);
    let r = sys::call_ran(sys::queue(&add).env("AGENT_QUEUE_START", "0"));
    if r.code == 0 {
        return Ok(());
    }
    // The last line is the refusal; the ones before it can be warnings that quote the task.
    let why = r.err.trim_end().lines().last().unwrap_or("no reason given");
    Err(format!("exit {}: {why}", r.code))
}

/// Reset the failed state of `runner`'s unit, which a recorded session item now owns: triage files a
/// fix(unit) row for any failed unit, so one failed step was two reds (ar-11926). The run, its verdict
/// and its journal keep the failure; only the unit's second copy of it goes.
fn reset_owned_unit(slug: &str, runner: &str) {
    let unit = runner_unit(runner);
    if !run(
        &["systemctl", "--user", "reset-failed", unit.as_str()],
        &Opt::quiet(),
    )
    .ok()
    {
        sys::logline(&format!("reaped job {slug}: reset-failed {unit} failed, so triage still files a fix(unit) row for it"));
    }
}

/// Whether `ledger` holds a run of `runner` that started after `at`: a later run's failure is not the
/// filed one's, so its unit state is left for triage.
fn ran_after(ledger: &str, runner: &str, at: i64) -> bool {
    ledger.lines().filter_map(json::parse).any(|r| {
        *r.at("name") == Value::Str(runner.into())
            && r.at("started").as_f64().is_some_and(|s| s > at as f64)
    })
}

/// Whether a failed job of `runner` files its own session: its conf sets JOB_FAIL=session (file_session).
pub(crate) fn runner_opens_session(runner: &str) -> bool {
    runner_name(runner)
        && std::fs::read_to_string(runner_conf(runner)).is_ok_and(|c| c.lines().any(opens_session))
}

/// Whether job item `it` failing files its own session, by the runner its `run:` names: the rollup
/// leaves such a job out, since that session is its follow-up (rollup.rs ends, ar-11268).
pub(super) fn fails_to_session(it: &Value) -> bool {
    run_words(it)
        .first()
        .is_some_and(|name| runner_opens_session(name))
}

/// The conf line `JOB_FAIL=session`, quoted or bare, with nothing after it.
fn opens_session(line: &str) -> bool {
    line.strip_prefix("JOB_FAIL=").is_some_and(|v| {
        let v = v.strip_prefix(['"', '\'']).unwrap_or(v);
        v.strip_suffix(['"', '\'']).unwrap_or(v) == "session"
    })
}

/// Close a running job item by the outcome word of its runner's run since the item started. One with
/// no such run past the grace and no live unit closes failed (the run was skipped by a pause or the
/// stop switch, or the unit failed before it wrote a record), never left running. A failed one files
/// its session item first (file_session), so the close's settle-after has a taker for what waits on it.
pub(super) fn reap_job(it: &Value, grace: i64) {
    let slug = shell_text(it.at("slug"));
    let words = run_words(it);
    let name = words.first().map_or("", String::as_str);
    // No start time is no window to read the ledger over: say so, leave the item.
    let started = key_text(it, "started");
    let Some(since) = Some(started)
        .filter(|s| !s.is_empty())
        .and_then(|s| clock::epoch_of(&s))
    else {
        return sys::logline(&format!(
            "reap: job {slug} has no readable started time, left running"
        ));
    };
    let dir = proof::Env::from_env().state_dir;
    let ledger = std::fs::read(dir.join("runs.jsonl")).unwrap_or_default();
    match finished_run(&String::from_utf8_lossy(&ledger), name, since) {
        Some(r) => {
            let ok = matches!(r.word.as_str(), "WORKED" | "NOOP");
            let note = format!("runner {name} ended {}", r.word);
            if ok {
                close(&slug, "ok", &note, "running", name);
                return;
            }
            let filed_run = r.finished.map(|at| (dir.join(name).join("fail_filed"), at));
            let finished = r.finished;
            let owned = file_session(it, name, &r.word, || run_output(&dir, name, &r), filed_run);
            let closed = close(&slug, "failed", &note, "running", name);
            let ledger = String::from_utf8_lossy(&ledger);
            if closed && owned && finished.is_some_and(|at| !ran_after(&ledger, name, at)) {
                reset_owned_unit(&slug, name);
            }
        }
        None if clock::now() - since >= grace && !unit_live(name) => {
            let note = format!("runner {name} left no run record {grace} s after the start: its start was skipped (a runners hold) or the unit failed; agentctl status {name}");
            file_session(it, name, "with no run record", String::new, None);
            close(&slug, "failed", &note, "running", name);
        }
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;

    #[test]
    fn ran_after_sees_only_a_later_start_of_the_same_runner() {
        let ledger = concat!(
            r#"{"name":"deploy-step","started":100,"finished":110}"#,
            "\n",
            r#"{"name":"other","started":200,"finished":210}"#,
            "\n",
        );
        assert!(!ran_after(ledger, "deploy-step", 110));
        assert!(ran_after(ledger, "deploy-step", 90));
        assert!(
            !ran_after(ledger, "deploy-step", 150),
            "another runner's later run is not this one's"
        );
    }

    #[test]
    fn finished_run_takes_the_first_run_of_the_runner_since_the_start() {
        let ledger = concat!(
            r#"{"name":"build","started":100,"outcome":"FAILED"}"#,
            "\n{torn\n",
            r#"{"name":"other","started":300,"outcome":"FAILED"}"#,
            "\n",
            r#"{"name":"build","started":200,"outcome":"WORKED","out":[3,9],"err":[0,2]}"#,
            "\n",
            r#"{"name":"build","started":400}"#,
        );
        let r = finished_run(ledger, "build", 200).unwrap();
        assert_eq!((r.word.as_str(), r.out, r.err), ("WORKED", (3, 9), (0, 2)));
        assert_eq!(finished_run(ledger, "build", 201).unwrap().word, "NONE");
        // NEGATIVE CONTROL: no run since the start is no run.
        assert!(finished_run(ledger, "build", 401).is_none());
    }

    #[test]
    fn run_output_is_the_run_s_own_bytes_and_its_last_lines() {
        let d = Scratch::new("job-output");
        let dir = &d.0;
        std::fs::write(dir.join("b.stdout.log"), "earlier\none\ntwo\nlater\n").unwrap();
        std::fs::write(dir.join("b.stderr.log"), "boom\n").unwrap();
        let run = |out, err| Run {
            word: String::new(),
            out,
            err,
            finished: None,
        };
        assert_eq!(
            run_output(dir, "b", &run((8, 16), (0, 5))),
            "one\ntwo\nboom"
        );
        assert_eq!(run_output(dir, "b", &run((0, 0), (0, 0))), "");
        let many: String = (0..60).map(|n| format!("{n}\n")).collect();
        std::fs::write(dir.join("m.stdout.log"), &many).unwrap();
        let out = run_output(dir, "m", &run((0, many.len() as u64), (0, 0)));
        assert!(out.starts_with("20\n") && out.ends_with("\n59"), "{out}");
    }

    #[test]
    fn filed_for_reads_only_this_run_given_to_this_fix() {
        let d = Scratch::new("job-filed");
        let f = d.0.join("fail_filed");
        std::fs::write(&f, "110 deploy-fix\n").unwrap();
        assert!(filed_for(&f, 110, "deploy-fix"));
        // NEGATIVE CONTROL: a later run, another item, or no record is not this run's filing.
        assert!(!filed_for(&f, 120, "deploy-fix"));
        assert!(!filed_for(&f, 110, "other-fix"));
        assert!(!filed_for(&d.0.join("none"), 110, "deploy-fix"));
    }

    #[test]
    fn a_conf_opens_a_session_only_by_the_whole_line() {
        for l in [
            "JOB_FAIL=session",
            "JOB_FAIL=\"session\"",
            "JOB_FAIL='session'",
        ] {
            assert!(opens_session(l), "{l}");
        }
        for l in [
            "JOB_FAIL=none",
            "#JOB_FAIL=session",
            "JOB_FAIL=session # x",
            " JOB_FAIL=session",
        ] {
            assert!(!opens_session(l), "{l}");
        }
    }

    #[test]
    fn runner_name_takes_what_agentctl_does() {
        assert!(runner_name("deploy-step") && runner_name("2x"));
        for n in ["", "-x", "../x", "Deploy", "a b"] {
            assert!(!runner_name(n), "{n}");
        }
    }
}
