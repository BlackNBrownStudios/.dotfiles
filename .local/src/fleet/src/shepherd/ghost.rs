//! The two CI acts the shepherd takes itself: ending a ghost run (queued with no job, which nothing
//! else ever finishes) and cancelling a failing sweep run that starves a runner pool.

use super::rows::{s, tostring};
use super::{ledger, sys, Ctx};
use fleet_base::clock::epoch_of;
use fleet_base::ere::Ere;
use fleet_base::json::{group_by, Value};

const RUN_URL: &str = r"github\.com/([^/]+/[^/]+)/actions/runs/([0-9]+)";

/// `<owner/repo>, <run id>` of a run url.
fn run_of(re: &Ere, url: &str) -> Option<(String, String)> {
    re.captures(url)?;
    Some((re.group(url, 1), re.group(url, 2)))
}

/// Each GitHub run the runner exporter lists as stuck (queued with no jobs, `waiting{stuck="true"}`,
/// whose value is its age) for `--ghost-age-h` or more, once: a run has a series per job name.
/// Err when the exporter cannot be read.
fn ghost_candidates(ctx: &Ctx) -> Result<Vec<(String, String)>, ()> {
    let q = format!(
        "github_actions_job_waiting{{stuck=\"true\",forge=\"github\"}} >= {}",
        ctx.ghost_age_h * 3600
    );
    let json = agent_core::prom::q(&q, None).map_err(|_| ())?;
    Ok(stuck_runs(&json))
}

/// The runs a Prometheus answer's series name by url, each once, in order.
fn stuck_runs(json: &str) -> Vec<(String, String)> {
    let re = Ere::new(RUN_URL);
    let doc = fleet_base::json::parse(json).unwrap_or(Value::Null);
    let mut runs: Vec<(String, String)> = doc
        .at("data")
        .at("result")
        .items()
        .iter()
        .filter_map(|r| run_of(&re, s(r.at("metric").at("url"))))
        .collect();
    runs.sort_by(|a, b| format!("{} {}", a.0, a.1).cmp(&format!("{} {}", b.0, b.1)));
    runs.dedup();
    runs
}

/// The run's age in hours (rc 0) when GitHub says it is still queued, was made `--ghost-age-h` or
/// more ago and has no job; else why it is no ghost (rc 1). Rc 2 when GitHub cannot be read, so the
/// run is asked about again next time rather than judged.
fn ghost_check(ctx: &Ctx, slug: &str, id: &str) -> (String, i32) {
    let run = sys::run(sys::cmd(&[
        "gh",
        "api",
        &format!("repos/{slug}/actions/runs/{id}"),
        "--jq",
        "[.status, .created_at] | @tsv",
    ]));
    if run.rc != 0 {
        return ("run unreadable".into(), 2);
    }
    let age = match queued_age(&run.out, sys::now(), ctx.ghost_age_h) {
        Ok(age) => age,
        Err(why) => return why,
    };
    let jobs = sys::run(sys::cmd(&[
        "gh",
        "api",
        &format!("repos/{slug}/actions/runs/{id}/jobs"),
        "--jq",
        ".total_count",
    ]));
    jobless(jobs.rc, &jobs.out, age)
}

/// The hours a run has been queued, from GitHub's `<status>\t<created_at>`; else [`ghost_check`]'s
/// answer for a run that is not queued, is younger than `age_h` or carries no readable time.
fn queued_age(run: &str, now: i64, age_h: i64) -> Result<i64, (String, i32)> {
    let (status, created) = run.split_once('\t').unwrap_or((run, ""));
    if status != "queued" {
        return Err((format!("status {status}"), 1));
    }
    let Some(created) = epoch_of(created) else {
        return Err(("no created_at".into(), 2));
    };
    let age = (now - created) / 3600;
    if age < age_h {
        return Err((format!("queued {age}h"), 1));
    }
    Ok(age)
}

/// [`ghost_check`]'s answer for a run queued `age` hours, from the call that counts its jobs.
fn jobless(rc: i32, count: &str, age: i64) -> (String, i32) {
    if rc != 0 {
        ("jobs unreadable".into(), 2)
    } else if count != "0" {
        (format!("{count} jobs"), 1)
    } else {
        (format!("{age}h"), 0)
    }
}

/// The last `(epoch, verdict)` of the run in ghost-runs.tsv.
fn ghost_last(ctx: &Ctx, url: &str) -> Option<(i64, String)> {
    let body = sys::slurp(&ctx.ledger.join("ghost-runs.tsv"));
    body.lines()
        .map(|l| l.split('\t').collect::<Vec<_>>())
        .rfind(|f| f.get(2) == Some(&url))
        .map(|f| (f[0].parse().unwrap_or(0), f[1].to_string()))
}

/// Whether the run was judged in the last `--ghost-age-h` hours and that verdict still stands: any
/// verdict in a dry run, any but would-cancel and cancel-failed once cancels are on (undeletable
/// stands, so a run GitHub will not delete is held), so the first live run ends what the dry runs
/// found. A run is asked about at most once a GHOST_AGE_H.
fn ghost_judged(ctx: &Ctx, last: Option<&(i64, String)>, live: bool) -> bool {
    let Some((t, v)) = last else {
        return false;
    };
    *t >= sys::now() - ctx.ghost_age_h * 3600
        && !(live && matches!(v.as_str(), "would-cancel" | "cancel-failed"))
}

/// A gh call that changes a run: Ok, or Err with its stderr (the refusal).
fn gh_act(args: &[&str]) -> Result<(), String> {
    let mut argv = vec!["gh", "api"];
    argv.extend_from_slice(args);
    let out = sys::run_err(sys::cmd(&argv));
    if out.rc == 0 {
        Ok(())
    } else {
        Err(out.out)
    }
}

/// The verdict on a ghost with cancels on, and gh's last answer. GitHub's cancel is tried first; a
/// run it refuses as not cancellable (HTTP 409; a ghost often is) gets force-cancel. A run
/// force-cancel refuses with 409 too is deleted, the one call left that ends it: a ghost has no job
/// and no log to lose (2026-11-24, ask 44Ljyz). A delete cannot be undone, so GitHub is asked again
/// just before it. A delete answered HTTP 403 "Could not delete the workflow run" is undeletable,
/// which only GitHub support can clear (2026-11-27, ask VBMlNu); any other refusal is cancel-failed.
/// Err(why) when GitHub did not answer the re-check. `act` is a gh call that changes the run `run`
/// ([`gh_act`]), `check` the re-check ([`ghost_check`]).
fn ghost_end(
    run: &str,
    why: &mut String,
    act: impl Fn(&[&str]) -> Result<(), String>,
    check: impl FnOnce() -> (String, i32),
) -> Result<(&'static str, String), String> {
    let out = match act(&["-X", "POST", &format!("{run}/cancel")]) {
        Ok(()) => return Ok(("cancelled", String::new())),
        Err(o) if !o.contains("HTTP 409") => return Ok(("cancel-failed", o)),
        Err(_) => act(&["-X", "POST", &format!("{run}/force-cancel")]),
    };
    match out {
        Ok(()) => return Ok(("force-cancelled", String::new())),
        Err(o) if !o.contains("HTTP 409") => {
            return Ok(("cancel-failed", format!("force-cancel: {o}")))
        }
        Err(_) => {}
    }
    let (w, rc) = check();
    *why = w;
    match rc {
        0 => Ok(match act(&["-X", "DELETE", run]) {
            Ok(()) => ("deleted", String::new()),
            Err(o) if o.contains("HTTP 403") && o.contains("Could not delete the workflow run") => {
                ("undeletable", format!("delete: {o}"))
            }
            Err(o) => ("cancel-failed", format!("delete: {o}")),
        }),
        1 => Ok(("kept", String::new())),
        _ => Err(why.clone()),
    }
}

/// gh's refusal on one line of at most 200 characters.
fn refusal(out: &str) -> String {
    let one: String = out
        .chars()
        .map(|c| {
            if matches!(c, '\t' | '\r' | '\n') {
                ' '
            } else {
                c
            }
        })
        .collect();
    let one = if one.is_empty() {
        "no answer from gh".to_string()
    } else {
        one
    };
    one.chars().take(200).collect()
}

/// The log line a verdict writes, if any: a cancel is an act, so the rundown carries it, a failed
/// one once; a verdict alone stays in ghost-runs.tsv.
fn ghost_log(
    ctx: &Ctx,
    url: &str,
    verdict: &str,
    why: &str,
    refusal: &str,
    last: &str,
) -> Option<String> {
    match verdict {
        "cancelled" | "force-cancelled" => Some(format!("ghost run {url}: {verdict}, queued {why} with no jobs")),
        "deleted" => Some(format!("ghost run {url}: deleted, queued {why} with no jobs; cancel and force-cancel answered HTTP 409")),
        "undeletable" if last != "undeletable" => Some(format!(
            "ghost run {url}: undeletable, queued {why} with no jobs ({refusal}); only GitHub support can clear it, asked again in {}h",
            ctx.ghost_age_h
        )),
        "cancel-failed" if last != "cancel-failed" => {
            Some(format!("ghost run {url}: cancel-failed, queued {why} with no jobs ({refusal}); tried again each run"))
        }
        _ => None,
    }
}

/// `fleet-shepherd ghost-runs`: judge each ghost run once a GHOST_AGE_H, and end it when the
/// shepherd conf's FLEET_SHEPHERD_GHOST_CANCEL is 1 (a dry run logs what it would do). The
/// conf line is the switch's one home, so a hand run reads what the timer run reads. GitHub's last
/// refusal goes in the ledger, the verdict line and the first log line, so a run that keeps failing
/// names its cause: 822 cancel-failed lines on 16 runs carried none (ar-244).
pub fn ghost_runs(ctx: &Ctx) -> i32 {
    if let Err(e) = ledger::mkdir_ledger(ctx) {
        return ledger::die(&e);
    }
    let live = ghost_switch();
    let Ok(cand) = ghost_candidates(ctx) else {
        println!("ghost-runs: the runner exporter is unreadable, so no run was judged");
        return 1;
    };
    let mut unread = String::new();
    for (slug, id) in cand {
        let url = format!("https://github.com/{slug}/actions/runs/{id}");
        let last = ghost_last(ctx, &url);
        if ghost_judged(ctx, last.as_ref(), live) {
            continue;
        }
        let (mut why, rc) = ghost_check(ctx, &slug, &id);
        let (verdict, out) = match rc {
            0 if !live => ("would-cancel", String::new()),
            0 => {
                let run = format!("repos/{slug}/actions/runs/{id}");
                match ghost_end(&run, &mut why, gh_act, || ghost_check(ctx, &slug, &id)) {
                    Ok(v) => v,
                    Err(w) => {
                        unread += &format!(" {url} ({w})");
                        continue;
                    }
                }
            }
            1 => ("kept", String::new()),
            _ => {
                unread += &format!(" {url} ({why})");
                continue;
            }
        };
        let last = last.map(|(_, v)| v).unwrap_or_default();
        ghost_record(ctx, &url, verdict, &why, &out, &last);
    }
    if !unread.is_empty() {
        println!("ghost-runs: GitHub did not answer, asked again next run:{unread}");
    }
    0
}

/// Whether ghost-runs ends runs: the FLEET_SHEPHERD_GHOST_CANCEL line of the shepherd's runner conf;
/// anything but 0 or 1 is a dry run, said once with why.
fn ghost_switch() -> bool {
    let why = match agent_core::conf::runner_value("shepherd", GHOST_CANCEL) {
        Ok(v) if v == "1" => return true,
        Ok(v) if v == "0" => return false,
        Ok(v) => format!("{v:?} is not 0 or 1"),
        Err(e) => e,
    };
    println!("ghost-runs: {GHOST_CANCEL} in the shepherd's conf is unreadable ({why}), so this is a dry run");
    false
}

/// The ghost-runs cancel switch's line in the shepherd's runner conf.
const GHOST_CANCEL: &str = "FLEET_SHEPHERD_GHOST_CANCEL";

/// A judged run's verdict: the log line when it is news, the ledger's ghost-runs.tsv row and the
/// stdout line, each carrying GitHub's refusal when it refused.
fn ghost_record(ctx: &Ctx, url: &str, verdict: &str, why: &str, out: &str, last: &str) {
    let refused = if matches!(verdict, "cancel-failed" | "undeletable") {
        refusal(out)
    } else {
        String::new()
    };
    if let Some(line) = ghost_log(ctx, url, verdict, why, &refused, last) {
        ledger::note(ctx, &line);
    }
    let note = if refused.is_empty() {
        why.to_string()
    } else {
        format!("{why}; {refused}")
    };
    let runs = ctx.ledger.join("ghost-runs.tsv");
    sys::report_write(
        &runs,
        sys::append(&runs, format!("{}\t{verdict}\t{url}\t{note}\n", sys::now())),
    );
    println!("ghost-runs: {verdict} {url} ({note})");
}

/// A pool's holder: `(slug, id, branch, held, busy)`.
type Holder = (String, String, String, usize, usize);

/// The run holding a pool: a Holder for the workflow_dispatch run on a
/// sweep/* branch holding more than half the busy runners running the pool's kind of job. Read from
/// the runner exporter: github_runner_state (one series per runner, the job's url carrying the run)
/// kept where ci_runner_job's kind is the pool, so the job's kind is the exporter's and no label
/// mapping is copied here. A runner row is never keyed by its job's kind: a slot that takes unity,
/// light and heavy runs any of them. Err when the exporter cannot be read.
fn sweep_holder(pool: &str) -> Result<Option<Holder>, ()> {
    let q = format!(
        "github_runner_state{{state=\"running\"}} and on (name) label_replace(ci_runner_job{{kind=\"{pool}\"}}, \"name\", \"$1\", \"runner\", \"(.+)\")"
    );
    holder_in(&agent_core::prom::q(&q, None).map_err(|_| ())?)
}

/// The Holder in the exporter's answer, one series per busy runner of the pool.
fn holder_in(json: &str) -> Result<Option<Holder>, ()> {
    let doc = fleet_base::json::parse(json).ok_or(())?;
    let Value::Arr(result) = doc.at("data").at("result") else {
        return Err(());
    };
    let re = Ere::new(RUN_URL);
    let runs: Vec<(String, String, String)> = result
        .iter()
        .map(|r| r.at("metric"))
        .filter(|m| {
            s(m.at("event")) == "workflow_dispatch" && s(m.at("branch")).starts_with("sweep/")
        })
        .filter_map(|m| {
            run_of(&re, s(m.at("url"))).map(|(slug, id)| (slug, id, tostring(m.at("branch"))))
        })
        .collect();
    let groups = group_by(runs, |r| Value::Str(r.1.clone()));
    let top = groups
        .iter()
        .reduce(|m, g| if g.len() >= m.len() { g } else { m });
    Ok(top.filter(|g| g.len() * 2 > result.len()).map(|g| {
        (
            g[0].0.clone(),
            g[0].1.clone(),
            g[0].2.clone(),
            g.len(),
            result.len(),
        )
    }))
}

/// The pool a `starved pool:<pool> @<episode>` fact names.
fn starved_pool(fact: &str) -> Option<String> {
    let re = Ere::new("^starved pool:([^ ]+) @[0-9]+$");
    re.is_match(fact).then(|| re.group(fact, 1))
}

/// The failed and the finished jobs of a run, from one conclusion a line.
fn tally(conclusions: &str) -> (usize, usize) {
    let finished = conclusions.lines().filter(|l| !l.is_empty());
    (
        finished.clone().filter(|l| *l == "failure").count(),
        finished.count(),
    )
}

/// A sweep is cancelled only when more than half its finished jobs failed.
fn mostly_failed(failed: usize, finished: usize) -> bool {
    failed * 2 > finished
}

/// `fleet-shepherd sweep-cancel <fact>`: a starved pool held by one failing sweep is the shepherd's
/// to clear: a sweep reruns, a held pool costs hours (2026-11-05: 7 of 8 frame-sweep shards failed
/// over 7h on the razer slots while every pass paged instead). Failures come from the run's jobs,
/// since a run GitHub reports as queued can hold running ones.
pub fn sweep_cancel(ctx: &Ctx, fact: &str) -> i32 {
    let Some(pool) = starved_pool(fact) else {
        eprintln!("usage: fleet-shepherd sweep-cancel 'starved pool:<pool> @<episode>'");
        return 2;
    };
    let say = |l: String| {
        println!("{l}");
        1
    };
    let (slug, id, branch, held, busy) = match sweep_holder(&pool) {
        Err(()) => {
            return say(format!(
                "sweep-cancel: the runner exporter is unreadable, so pool {pool} stays"
            ))
        }
        Ok(None) => {
            return say(format!(
                "sweep-cancel: no sweep run holds most of pool {pool}"
            ))
        }
        Ok(Some(h)) => h,
    };
    let q = ".jobs[] | select(.status == \"completed\") | .conclusion";
    let jobs = sys::run(sys::cmd(&[
        "gh",
        "api",
        &format!("repos/{slug}/actions/runs/{id}/jobs"),
        "--paginate",
        "-q",
        q,
    ]));
    if jobs.rc != 0 {
        return say(format!(
            "sweep-cancel: run {id}'s jobs are unreadable, so it stays"
        ));
    }
    let (failed, finished) = tally(&jobs.out);
    let tally = format!("{failed} of {finished} finished jobs failed");
    if !mostly_failed(failed, finished) {
        return say(format!("sweep-cancel: run {id} ({branch}) holds {held} of {busy} {pool} runners, but {tally}: it stays"));
    }
    if sys::quiet(sys::cmd(&["gh", "run", "cancel", &id, "-R", &slug])) != 0 {
        return say(format!("sweep-cancel: gh run cancel {id} -R {slug} failed"));
    }
    let url = format!("https://github.com/{slug}/actions/runs/{id}");
    // The run is cancelled either way, so a lost response does not fail the verb.
    if let Err(e) = crate::bench_store::respond(fact, "shepherd", "cancelled", &url) {
        eprintln!("fleet-shepherd: sweep-cancel: its response was not recorded: {e}");
    }
    ledger::note(ctx, &format!("cancelled sweep run {id} ({branch}): it held {held} of {busy} {pool} runners and {tally}"));
    println!("cancelled {url}: held {held} of {busy} {pool} runners, {tally}");
    println!("tell the session on {branch}: its sweep run {id} was cancelled because it held pool {pool} with {failed} of {finished} jobs failed; fix the failure before rerunning it");
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shepherd::cli::tests::ctx;
    use fleet_base::test_util::Scratch;

    #[test]
    fn a_refusal_is_one_line_of_at_most_200_characters() {
        assert_eq!(refusal(""), "no answer from gh");
        assert_eq!(refusal("HTTP 409\tno\r\nway"), "HTTP 409 no  way");
        assert_eq!(refusal(&"x".repeat(300)).len(), 200);
    }

    #[test]
    fn only_a_starved_pool_fact_names_a_pool() {
        assert_eq!(
            starved_pool("starved pool:unity @12").as_deref(),
            Some("unity")
        );
        assert_eq!(starved_pool("starved pool:unity"), None);
        assert_eq!(starved_pool("starved pool:a b @1"), None);
    }

    #[test]
    fn a_run_url_gives_its_repo_and_id() {
        let re = Ere::new(RUN_URL);
        let got = run_of(&re, "https://github.com/o/r/actions/runs/42/job/7");
        assert_eq!(got, Some(("o/r".into(), "42".into())));
        assert_eq!(run_of(&re, "https://example.com/x"), None);
    }

    fn ledger_ctx(name: &str) -> (Scratch, Ctx) {
        let d = Scratch::new(name);
        let c = ctx(&d.0);
        std::fs::create_dir_all(&c.ledger).unwrap();
        (d, c)
    }

    #[test]
    fn a_stuck_run_is_listed_once_however_many_series_it_has() {
        let m = |run: &str| {
            format!(r#"{{"metric":{{"url":"https://github.com/o/r/actions/runs/{run}"}}}}"#)
        };
        let json = format!(
            r#"{{"data":{{"result":[{},{},{},{{"metric":{{}}}}]}}}}"#,
            m("9"),
            m("10"),
            m("9")
        );
        let run = |id: &str| ("o/r".to_string(), id.to_string());
        assert_eq!(stuck_runs(&json), [run("10"), run("9")]);
        assert!(stuck_runs("no json").is_empty());
    }

    #[test]
    fn a_ghost_is_queued_past_the_age_with_no_job() {
        let now = epoch_of("2026-12-02T12:30:00Z").unwrap();
        let age = |run: &str| queued_age(run, now, 24);
        assert_eq!(age("queued\t2026-12-01T12:00:00Z"), Ok(24));
        assert_eq!(
            age("queued\t2026-12-01T13:00:00Z"),
            Err(("queued 23h".into(), 1))
        );
        assert_eq!(
            age("completed\t2026-11-01T12:00:00Z"),
            Err(("status completed".into(), 1))
        );
        assert_eq!(age("queued"), Err(("no created_at".into(), 2)));
        assert_eq!(jobless(0, "0", 30), ("30h".into(), 0));
        assert_eq!(jobless(0, "2", 30), ("2 jobs".into(), 1));
        assert_eq!(jobless(1, "0", 30), ("jobs unreadable".into(), 2));
    }

    type End = Result<(&'static str, String), String>;

    /// Run ghost_end with gh's answers in order and the re-check's; gives the verdict, the reason and
    /// the calls made.
    fn end(answers: &[Result<(), &str>], check: (&str, i32)) -> (End, String, Vec<String>) {
        let calls = std::cell::RefCell::new(Vec::new());
        let mut why = "30h".to_string();
        let got = ghost_end(
            "RUN",
            &mut why,
            |a| {
                let mut calls = calls.borrow_mut();
                calls.push(a[1..].join(" "));
                answers[calls.len() - 1].map_err(str::to_string)
            },
            || (check.0.to_string(), check.1),
        );
        (got, why, calls.into_inner())
    }

    #[test]
    fn a_ghost_is_deleted_only_when_both_cancels_answer_409_and_it_is_still_a_ghost() {
        let conflict = Err("gh: no (HTTP 409)");
        let ok = |v: &'static str, out: &str| -> End { Ok((v, out.to_string())) };
        assert_eq!(
            end(&[Ok(())], ("", 0)),
            (
                ok("cancelled", ""),
                "30h".into(),
                vec!["POST RUN/cancel".into()]
            )
        );
        assert_eq!(
            end(&[Err("HTTP 500")], ("", 0)).0,
            ok("cancel-failed", "HTTP 500")
        );
        assert_eq!(
            end(&[conflict, Ok(())], ("", 0)).0,
            ok("force-cancelled", "")
        );
        assert_eq!(
            end(&[conflict, Err("HTTP 502")], ("", 0)).0,
            ok("cancel-failed", "force-cancel: HTTP 502")
        );
        let (got, why, calls) = end(&[conflict, conflict, Ok(())], ("31h", 0));
        assert_eq!((got, why.as_str()), (ok("deleted", ""), "31h"));
        assert_eq!(
            calls,
            ["POST RUN/cancel", "POST RUN/force-cancel", "DELETE RUN"]
        );
        let (got, _, calls) = end(&[conflict, conflict], ("1 jobs", 1));
        assert_eq!((got, calls.len()), (ok("kept", ""), 2), "no delete");
        let (got, _, calls) = end(&[conflict, conflict], ("run unreadable", 2));
        assert_eq!((got, calls.len()), (Err("run unreadable".into()), 2));
    }

    #[test]
    fn only_githubs_own_delete_refusal_is_undeletable() {
        let conflict = Err("HTTP 409");
        let end = |o: &'static str| end(&[conflict, conflict, Err(o)], ("30h", 0)).0.unwrap();
        let full = "Could not delete the workflow run (HTTP 403)";
        assert_eq!(end(full), ("undeletable", format!("delete: {full}")));
        assert_eq!(end("rate limit (HTTP 403)").0, "cancel-failed");
        assert_eq!(
            end("Could not delete the workflow run (HTTP 500)").0,
            "cancel-failed"
        );
    }

    #[test]
    fn a_judged_run_waits_out_its_age_unless_a_live_run_can_end_it() {
        let (_d, c) = ledger_ctx("ghost-judged");
        let now = sys::now();
        let judged =
            |h: i64, v: &str, live| ghost_judged(&c, Some(&(now - h * 3600, v.into())), live);
        assert!(!ghost_judged(&c, None, false));
        assert!(judged(23, "kept", true));
        assert!(!judged(25, "kept", true));
        assert!(judged(1, "would-cancel", false));
        assert!(!judged(1, "would-cancel", true));
        assert!(!judged(1, "cancel-failed", true));
        assert!(judged(1, "undeletable", true));
    }

    #[test]
    fn a_verdict_is_recorded_with_the_refusal_and_the_last_one_read_back() {
        let (_d, c) = ledger_ctx("ghost-record");
        assert_eq!(ghost_last(&c, "u1"), None);
        ghost_record(&c, "u1", "kept", "2 jobs", "ignored", "");
        ghost_record(&c, "u2", "kept", "3 jobs", "", "");
        ghost_record(&c, "u1", "cancel-failed", "30h", "HTTP 500", "kept");
        let rows = sys::slurp(&c.ledger.join("ghost-runs.tsv"));
        let notes: Vec<&str> = rows.lines().filter_map(|l| l.split('\t').nth(3)).collect();
        assert_eq!(notes, ["2 jobs", "3 jobs", "30h; HTTP 500"]);
        let (at, v) = ghost_last(&c, "u1").unwrap();
        assert_eq!(v, "cancel-failed");
        assert!((sys::now() - at).abs() < 60);
        let log = ledger::log_text(&c.ledger);
        assert!(
            log.contains("ghost run u1: cancel-failed, queued 30h"),
            "{log}"
        );
        assert!(!log.contains("ghost run u2"), "a kept run is no act");
    }

    #[test]
    fn an_end_is_logged_each_time_and_a_failure_once() {
        let (_d, c) = ledger_ctx("ghost-log");
        let logged = |v: &str, last: &str| ghost_log(&c, "u", v, "30h", "no", last).is_some();
        for act in ["cancelled", "force-cancelled", "deleted"] {
            assert!(logged(act, act), "{act}");
        }
        for fail in ["undeletable", "cancel-failed"] {
            assert!(logged(fail, "kept"), "{fail}");
            assert!(!logged(fail, fail), "{fail} again");
        }
        assert!(!logged("would-cancel", ""));
        assert!(!logged("kept", ""));
    }

    #[test]
    fn a_sweep_holds_a_pool_with_more_than_half_its_runners() {
        let on = |event: &str, branch: &str, run: &str| {
            format!(
                r#"{{"metric":{{"event":"{event}","branch":"{branch}","url":"https://github.com/o/r/actions/runs/{run}/job/1"}}}}"#
            )
        };
        let sweep = on("workflow_dispatch", "sweep/x", "7");
        let pr = on("pull_request", "sweep/x", "8");
        let other = on("workflow_dispatch", "main", "9");
        let held = |rows: &[&String]| {
            let rows: Vec<&str> = rows.iter().map(|r| r.as_str()).collect();
            holder_in(&format!(r#"{{"data":{{"result":[{}]}}}}"#, rows.join(","))).unwrap()
        };
        assert_eq!(
            held(&[&sweep, &pr, &sweep]),
            Some(("o/r".into(), "7".into(), "sweep/x".into(), 2, 3))
        );
        assert_eq!(held(&[&sweep, &pr]), None, "half is not most");
        let small = on("workflow_dispatch", "sweep/y", "9");
        assert_eq!(
            held(&[&sweep, &sweep, &sweep, &small]),
            Some(("o/r".into(), "7".into(), "sweep/x".into(), 3, 4)),
            "the largest run, whichever comes first"
        );
        assert_eq!(held(&[&pr, &pr]), None, "no dispatch");
        assert_eq!(held(&[&other, &other]), None, "no sweep branch");
        assert_eq!(held(&[]), None);
        assert_eq!(holder_in("no json"), Err(()));
        assert_eq!(holder_in(r#"{"data":{}}"#), Err(()));
    }

    #[test]
    fn a_sweep_stays_until_more_than_half_its_finished_jobs_failed() {
        assert_eq!(tally("failure\n\nsuccess\nfailure\n"), (2, 3));
        assert!(mostly_failed(2, 3));
        assert!(!mostly_failed(1, 2));
        assert!(!mostly_failed(0, 0));
    }
}
