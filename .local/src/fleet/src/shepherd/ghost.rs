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
    let re = Ere::new(RUN_URL);
    let doc = fleet_base::json::parse(&json).unwrap_or(Value::Null);
    let mut runs: Vec<(String, String)> = doc
        .at("data")
        .at("result")
        .items()
        .iter()
        .filter_map(|r| run_of(&re, s(r.at("metric").at("url"))))
        .collect();
    runs.sort_by(|a, b| format!("{} {}", a.0, a.1).cmp(&format!("{} {}", b.0, b.1)));
    runs.dedup();
    Ok(runs)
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
    let (status, created) = run.out.split_once('\t').unwrap_or((&run.out, ""));
    if status != "queued" {
        return (format!("status {status}"), 1);
    }
    let Some(created) = epoch_of(created) else {
        return ("no created_at".into(), 2);
    };
    let age = (sys::now() - created) / 3600;
    if age < ctx.ghost_age_h {
        return (format!("queued {age}h"), 1);
    }
    let jobs = sys::run(sys::cmd(&[
        "gh",
        "api",
        &format!("repos/{slug}/actions/runs/{id}/jobs"),
        "--jq",
        ".total_count",
    ]));
    if jobs.rc != 0 {
        return ("jobs unreadable".into(), 2);
    }
    if jobs.out != "0" {
        return (format!("{} jobs", jobs.out), 1);
    }
    (format!("{age}h"), 0)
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
/// Err(why) when GitHub did not answer the re-check.
fn ghost_end(
    ctx: &Ctx,
    slug: &str,
    id: &str,
    why: &mut String,
) -> Result<(&'static str, String), String> {
    let run = format!("repos/{slug}/actions/runs/{id}");
    let out = match gh_act(&["-X", "POST", &format!("{run}/cancel")]) {
        Ok(()) => return Ok(("cancelled", String::new())),
        Err(o) if !o.contains("HTTP 409") => return Ok(("cancel-failed", o)),
        Err(_) => gh_act(&["-X", "POST", &format!("{run}/force-cancel")]),
    };
    match out {
        Ok(()) => return Ok(("force-cancelled", String::new())),
        Err(o) if !o.contains("HTTP 409") => {
            return Ok(("cancel-failed", format!("force-cancel: {o}")))
        }
        Err(_) => {}
    }
    let (w, rc) = ghost_check(ctx, slug, id);
    *why = w;
    match rc {
        0 => Ok(match gh_act(&["-X", "DELETE", &run]) {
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
/// setting runner.shepherd.FLEET_SHEPHERD_GHOST_CANCEL is 1 (a dry run logs what it would do). The
/// setting is the switch's one home, so a hand run reads what the timer run reads. GitHub's last
/// refusal goes in the ledger, the verdict line and the first log line, so a run that keeps failing
/// names its cause: 822 cancel-failed lines on 16 runs carried none (ar-244).
pub fn ghost_runs(ctx: &Ctx) -> i32 {
    if let Err(e) = ledger::mkdir_ledger(ctx) {
        return ledger::die(&e);
    }
    let live = ghost_switch(ctx);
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
            0 => match ghost_end(ctx, &slug, &id, &mut why) {
                Ok(v) => v,
                Err(w) => {
                    unread += &format!(" {url} ({w})");
                    continue;
                }
            },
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

/// Whether ghost-runs ends runs: the setting runner.shepherd.FLEET_SHEPHERD_GHOST_CANCEL, read in
/// process (agent_core::settings); anything but 0 or 1 is a dry run, said once.
fn ghost_switch(ctx: &Ctx) -> bool {
    let key = "runner.shepherd.FLEET_SHEPHERD_GHOST_CANCEL";
    let local = ctx.bin.join("..");
    let setting = agent_core::settings::Settings::from_env(&agent_core::settings::checkout(&local))
        .and_then(|s| s.get(key))
        .map_err(|e| agent_core::settings::say("fleet-shepherd", &e))
        .ok();
    match setting.as_deref() {
        Some("1") => true,
        Some("0") => false,
        _ => {
            println!("ghost-runs: runner.shepherd.FLEET_SHEPHERD_GHOST_CANCEL is unreadable (not 0 or 1), so this is a dry run");
            false
        }
    }
}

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
    let _ = sys::append(
        &ctx.ledger.join("ghost-runs.tsv"),
        &format!("{}\t{verdict}\t{url}\t{note}\n", sys::now()),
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
    let json = agent_core::prom::q(&q, None).map_err(|_| ())?;
    let doc = fleet_base::json::parse(&json).ok_or(())?;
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
    let finished = jobs.out.lines().filter(|l| !l.is_empty()).count();
    let failed = jobs.out.lines().filter(|l| *l == "failure").count();
    let tally = format!("{failed} of {finished} finished jobs failed");
    if failed * 2 <= finished {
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
}
