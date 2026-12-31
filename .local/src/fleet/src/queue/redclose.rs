//! `red-close-check --slug <s>`: the three checks of a red item's done ok, run before the queue lock (moveverbs.rs
//! move_), the watch's, the unit's, then the cause's; each refusal exits 6 (AQ_EX_WATCH_OPEN), so reap and the shepherd park
//! the item in review and close it on the first pass after its red clears.
//!
//! The watch check: a red item for a Sentinel watch (item_watch) closes ok only while the watch reads OK on a
//! recheck (watch_probe), not known here, quarantined under an owner, or routed to `alert` or `owned:<row>`
//! (watch_route_owned: such an item's job is the ask or the owner, not the red). Its fix lands with agent-land,
//! which resolves the watch with the PR. An `errored since` item (errored) is the probe's fault, not the watched
//! system's, so it closes once the probe reads again, TRIP included: triage retires its row then and files the trip
//! as a row of its own (ar-11580, ar-12843).
//!
//! The cause check: a red item with a cause: and no watch (a runner, unit, alert, log or hold red) closes ok while
//! triage still lists that cause (`fleet-triage triage --causes`) only once it holds its proof: merged:, which
//! triage reads as the cause's owner past the close (bench/causes.rs), or proves_at:, its fixer's time the probe can
//! first read the fix. Else triage reads the close as a try that did not hold, reopens the row and escalates
//! (ar-9703, plan pasted-content-id-4d39-abstract-llama P7). A landed_by_other close names no merge of its own, so
//! triage reads it as a try too and it needs proves_at the same way. The list takes seconds, hence before the
//! lock; one that cannot be read is said on stderr and lets the close through, as a watch not known here does.
//!
//! The unit check: a red item for triage's fix(unit) row (item_unit, `fix(unit): <unit> failed...`) closes ok only once
//! systemctl no longer lists its unit as failed, merged: and proves_at: or not, since the cause check alone let one close
//! while the unit still read failed (ar-13034). The list is the one reader fleet-bench's triage reads too
//! (failed_units.rs); one that cannot be read is said on stderr and lets the close
//! through, as an unread cause list does. agent-land's watch-gate refuses on it too.
//!
//! A CronJob's alert clears only on the job's next run (ar-10954), so a merged close of one with no proves_at: takes
//! that run's time from Prometheus (`alert_clears`, read before the lock; close.rs proves_stamp writes it with the close),
//! and the refusal of an unmerged one names it. Any other alert clears once its rule's longest range window has aged
//! past the fix (`increase(x[1h])` holds a pre-fix event an hour), so its close takes now plus that window, off the rule's
//! expr in Prometheus's rules API, the expr Alertmanager's generatorURL carries (ar-12512).
//!
//! The helpers are the one home of the red item's watch reads: agent-land's watch gates call
//! them as store ops (below); fleet-dispatch's reap (dispatch/reapclose.rs) and fleet-sessions' watch_wait_text
//! (sessions/stops.rs) call watch_close_held and causes_file in process.
//!
//! Exit: 0 the close may go on (notes on stderr); 6 refused (why on stderr); 1 twin copies (said on stderr); 75 the watch loop
//! could not take its lock (re-run); 64 a bad call.
//!
//! The ops agent-land and fleet-dispatch call (item JSON on stdin):
//! - `watch-gate [--pr <owner/repo#N>]`: agent-land's watch gates (gate/item.rs) after the merge: the watch of
//!   each cause the item took over, each of ADOPT_WATCHES for an item adopt-prs filed, the item's failed unit, then
//!   the item's own watch (see watch_gate). Notes on stdout, each left-to-triage line on stderr; exit 1 refused, the reason its last stdout line.
//! - `json-watch` -> the watch of a red item for a Sentinel watch, else nothing; exit 0.
//! - `adopt-watches` (no stdin) -> ADOPT_WATCHES, space-separated, for fleet-dispatch's adopt_due and adopt_recheck.

use super::cli::{find_item, EX_TEMPFAIL};
use super::hold::{body, has_word, head};
use super::story::{self, last_line, Extra};
use super::writers;
use crate::board_keys::{is_error_key, key_watch, owned_route, WATCH_KEY_ERE};
use fleet_base::call::Call;
use fleet_base::clock;
use fleet_base::ere::Ere;
use fleet_base::json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(crate) const OPS: [(&str, &[&str]); 4] = [
    ("red-close-check", &["--slug", "--held"]),
    ("watch-gate", &["--pr"]),
    ("json-watch", &[]),
    ("adopt-watches", &[]),
];

/// ADOPT_WATCHES: the watches whose probes list the PRs adopt-prs owns (fleet-bench prs --check stranded and --check
/// blocked). fleet-dispatch's cmd_adopt_prs runs once for each probe of any of them while it reads TRIP (adopt_due) and
/// rechecks each once it queues an owner (adopt_recheck), and agent-land rechecks each when it lands an item adopt-prs
/// filed (watch_gate), so the owner or the merge clears the red that minute, not at the next probe. pr-blocked
/// is here since ar-9893: its ownerless conflicting and red PRs had no owner. The env var of that name overrides it.
const ADOPT_WATCHES: &str = "pr-stranded pr-blocked";

/// mechanism: AQ_EX_WATCH_OPEN, the exit move and reap read as a red close refused.
const EX_WATCH_OPEN: i32 = 6;

/// The programs the checks ask: on PATH, and a run's exit and output (stderr joined when `merged`, else dropped).
pub(crate) trait Progs {
    fn on_path(&self, prog: &str) -> bool;
    fn run(&self, prog: &str, args: &[&str], merged: bool) -> (i32, String);
    /// An instant Prometheus query's JSON; None when it cannot be read.
    fn prom(&self, _query: &str) -> Option<String> {
        None
    }
    /// Prometheus's alerting rules named `alert` (`/api/v1/rules`), as JSON; None when they cannot be read.
    fn rules(&self, _alert: &str) -> Option<String> {
        None
    }
    /// The failed user units, `<unit> TAB <Result> TAB <LoadState> TAB <Transient>` a line; None when systemctl
    /// cannot list them.
    fn failed_units(&self) -> Option<String> {
        None
    }
}

pub(crate) struct Real;

impl Progs for Real {
    fn on_path(&self, prog: &str) -> bool {
        writers::on_path(prog)
    }

    fn run(&self, prog: &str, args: &[&str], merged: bool) -> (i32, String) {
        let mut cmd = Command::new(prog);
        cmd.args(args);
        story::exec(
            cmd,
            &Extra {
                merged,
                ..Extra::default()
            },
        )
    }

    fn prom(&self, query: &str) -> Option<String> {
        agent_core::prom::q(query, None).ok()
    }

    fn rules(&self, alert: &str) -> Option<String> {
        let base = agent_core::prom::config("CC_PROM_URL")?;
        let params = [("type", "alert"), ("rule_name[]", alert)];
        agent_core::prom::api(&base, "rules", &params).ok()
    }

    fn failed_units(&self) -> Option<String> {
        crate::failed_units::read(&["systemctl".into()])
    }
}

/// Where the cause list comes from: RED_CAUSES_FILE (fleet-dispatch reap reads the list once a pass) when set,
/// else `fleet-triage triage --causes` bounded by 60 s.
struct Causes {
    file: String,
    secs: String,
}

impl Causes {
    fn from_env() -> Self {
        let var = |k: &str| std::env::var(k).unwrap_or_default();
        Causes {
            file: var("RED_CAUSES_FILE"),
            // mechanism: a bound on one read, past which the close goes through, no operator choice; measured: six
            // reads took 7.5 to 10.1 s on the workstation at load 2.6 to 5 (2026-12-16)
            secs: "60".into(),
        }
    }
}

pub(crate) fn run(c: &Call) -> Result<i32, String> {
    if c.op == "red-close-check" {
        return close_check(c);
    }
    let p = &Real;
    if c.op == "adopt-watches" {
        fleet_base::call::emit(adopt_watches().join(" "));
        return Ok(0);
    }
    let item = fleet_base::json::parse(&c.stdin_text()?)
        .ok_or(format!("{}: stdin is no item JSON", c.op))?;
    match c.op.as_str() {
        "watch-gate" => {
            let (refused, said) =
                watch_gate(&item, c.flag("--pr").unwrap_or(""), p, &Causes::from_env());
            for l in said {
                match l {
                    Said::Out(l) => fleet_base::call::emit(l),
                    Said::Err(l) => eprintln!("{l}"),
                }
            }
            Ok(refused.map_or(0, |why| {
                fleet_base::call::emit(why);
                1
            }))
        }
        "json-watch" => {
            if let Some(w) = json_watch(&item) {
                fleet_base::call::emit(w);
            }
            Ok(0)
        }
        op => Err(format!("store: no op {op}")),
    }
}

/// The pass's red causes list `f` a red close of `item` reads (fleet-dispatch reap's RED_CAUSES_FILE): None
/// for an item whose close reads no cause, else whether the list was read (written now, or by an earlier close
/// of this pass); a list that could not be read leaves `f` empty.
pub(crate) fn causes_file(item: &Value, f: &Path) -> Result<Option<bool>, String> {
    if json_cause_needs(item).is_empty() {
        return Ok(None);
    }
    Ok(Some(
        f.exists() || red_causes_file(&Real, &Causes::from_env(), f)?,
    ))
}

/// causes_file's write: the cause list into `f` through `f.tmp`; false when it could not be read, `f` then empty.
fn red_causes_file(p: &dyn Progs, causes: &Causes, f: &Path) -> Result<bool, String> {
    let out = red_causes(p, causes);
    let text = out
        .as_deref()
        .filter(|o| !o.is_empty())
        .map(|o| format!("{o}\n"));
    agent_core::files::replace(f, text.unwrap_or_default())
        .map_err(|e| format!("red causes file {}: {e}", f.display()))?;
    Ok(out.is_some())
}

/// ADOPT_WATCHES, its env var of that name else the default (also fleet-dispatch adopt-prs's recheck).
pub(crate) fn adopt_watches() -> Vec<String> {
    let env = std::env::var("ADOPT_WATCHES").unwrap_or_default();
    let list = if env.trim().is_empty() {
        ADOPT_WATCHES.to_string()
    } else {
        env
    };
    list.split_whitespace().map(String::from).collect()
}

/// A line watch-gate says: a note on stdout, or a left-to-triage line on stderr.
#[derive(Debug, PartialEq)]
enum Said {
    Out(String),
    Err(String),
}

/// watch_gate: a red item for a Sentinel watch cannot close ok while its watch's probe still trips. The PR merged, so
/// with a `pr` naming its repo it resolves the watch (the loop records the merge as the fix watermark, which a windowed
/// probe counts from) and rechecks; a bare #N rechecks only. A watch routed to `alert` or `owned:` is the ask's or the
/// owner's job, so it never refuses on one, and its PR still resolves it; one quarantined under an owner lands with a
/// line saying under whom (ar-5973). First, never refusing: an item that took over another red's cause (fix-red
/// section 6 tags it cause:) resolves that red's watch with this PR too, so a watch probed daily reads the fix now
/// (ar-9891); and an item adopt-prs filed (tag adopt) rechecks each of ADOPT_WATCHES, so the watch drops the PR it
/// owned now (ar-9842); a recheck, since that merge is no fix of the watch. A red item for a failed unit refuses while
/// systemctl still lists the unit as failed (unit_held). Returns the refusal, if any, and the notes.
fn watch_gate(
    item: &Value,
    pr: &str,
    p: &dyn Progs,
    causes: &Causes,
) -> (Option<String>, Vec<Said>) {
    let own = json_watch(item).unwrap_or_default();
    let pr = if pr.contains('/') { pr } else { "" };
    let tags = text(item, "tags");
    let mut said = taken_watches(&tags, &own, pr, p, causes);
    if has_word(&tags, "adopt") {
        for w in adopt_watches().into_iter().filter(|w| *w != own) {
            said.push(match probe(p, "recheck", &w, "", false) {
                (0, out) => Said::Out(format!("{out} (this adopted PR's watch)")),
                (_, out) => Said::Err(format!(
                    "agent-land: {out} (this adopted PR's watch, left to triage)"
                )),
            });
        }
    }
    let title = json_red(item).1;
    if let Some(u) = item_unit(&tags, &title) {
        match unit_held(p, u) {
            Ok(Some(why)) => return (Some(why), said),
            Ok(None) => {}
            Err(why) => said.push(Said::Err(format!("agent-land: {why}"))),
        }
    }
    if own.is_empty() {
        return (None, said);
    }
    if let Some(route) = route_owned(p, &own) {
        // Only the refusal is the owner's: the merge is still the fix watermark, so a windowed probe counts from it.
        if !pr.is_empty() {
            let (rc, out) = probe(p, "resolve", &own, pr, false);
            if rc != 0 {
                said.push(Said::Err(format!(
                    "agent-land: the fix watermark for {own}: {out}"
                )));
            }
        }
        said.push(Said::Out(format!(
            "watch {own} routes to {route}, so its close is not probed"
        )));
        return (None, said);
    }
    match probe(
        p,
        if pr.is_empty() { "recheck" } else { "resolve" },
        &own,
        pr,
        json_errored(item),
    ) {
        (0, out) => {
            said.push(Said::Out(out));
            (None, said)
        }
        (_, out) => (Some(out), said),
    }
}

/// watch_gate's taken causes: each cause: in `tags` whose red triage lists as another watch than `own` resolves that
/// watch with `pr` (rechecks it with none). The red causes are read only for a cause: that is not just the item's own
/// watch's one. Never refuses: each line is a note or a left-to-triage line.
fn taken_watches(tags: &str, own: &str, pr: &str, p: &dyn Progs, causes: &Causes) -> Vec<Said> {
    let hashes: Vec<&str> = tags
        .split_whitespace()
        .filter_map(|t| t.strip_prefix("cause:"))
        .filter(|h| !h.is_empty())
        .collect();
    if hashes.is_empty() || (!own.is_empty() && hashes.len() == 1) {
        return Vec::new();
    }
    let Some(list) = red_causes(p, causes) else {
        return vec![Said::Err("agent-land: the causes this item took over were not resolved (fleet-triage triage --causes could not be read)".into())];
    };
    let ere = Ere::new(WATCH_KEY_ERE);
    let verb = if pr.is_empty() { "recheck" } else { "resolve" };
    hashes
        .iter()
        .filter_map(|h| cause_key(&list, h).and_then(|k| key_watch(&ere, k)))
        .filter(|w| !w.is_empty() && w != own)
        .map(|w| match probe(p, verb, &w, pr, false) {
            (0, out) => Said::Out(format!("{out} (a red this item took over)")),
            (_, out) => Said::Err(format!(
                "agent-land: {out} (a red this item took over, left to triage)"
            )),
        })
        .collect()
}

/// The key of the first line of triage's cause list whose tags hold `cause:<h>`.
fn cause_key<'a>(list: &'a str, h: &str) -> Option<&'a str> {
    let tag = format!("cause:{h}");
    list.lines().find_map(|l| {
        let mut f = l.split('\t');
        let tags = f.next().unwrap_or("");
        tags.split(' ')
            .any(|t| t == tag)
            .then(|| f.next().unwrap_or(""))
    })
}

/// red-close-check: the checks of the item `--slug` names, their lines on stderr.
fn close_check(c: &Call) -> Result<i32, String> {
    let slug = c.need("--slug")?;
    let dir = Path::new(c.need("--dir")?);
    let f = match find_item(c, dir, slug, false, None)? {
        // Twins exit 1, as store_rc ends a move that finds them; a busy lock keeps its 75.
        Err(rc) => return Ok(if rc == EX_TEMPFAIL { rc } else { 1 }),
        Ok(None) => return Ok(0),
        Ok(Some(f)) => f,
    };
    let (rc, said) = check(&Red::read(slug, &f), &Real, &Causes::from_env());
    for l in said {
        eprintln!("{l}");
    }
    Ok(rc)
}

/// The fields of the item the checks read.
struct Red<'a> {
    slug: &'a str,
    tags: String,
    title: String,
    merged: String,
    proves_at: String,
}

impl<'a> Red<'a> {
    fn read(slug: &'a str, f: &Path) -> Self {
        let fs = f.to_string_lossy();
        let mut title = head(&fs, "title");
        if title.is_empty() {
            title = body(f).split('\n').next().unwrap_or("").to_string();
        }
        Red {
            slug,
            tags: head(&fs, "tags"),
            title,
            merged: head(&fs, "merged"),
            proves_at: head(&fs, "proves_at"),
        }
    }
}

/// When the red alert item in `f` can first read clear (alert_clears), for its close ok to stamp (close.rs proves_stamp),
/// else empty: the item is no red alert's, has neither a merge nor a proves_at: and so claims no fix, or nothing holds
/// its alert past the fix. A Prometheus that cannot be read is said on stderr and leaves the close as it is.
pub(super) fn alert_run(slug: &str, f: &Path) -> String {
    let (at, said) = close_run(&Red::read(slug, f), &Real, clock::now());
    if let Some(l) = said {
        eprintln!("{l}");
    }
    at
}

fn close_run(i: &Red, p: &dyn Progs, now: i64) -> (String, Option<String>) {
    let own = !i.proves_at.is_empty();
    if i.merged.is_empty() && !own {
        return (String::new(), None);
    }
    match alert_clears(i, p, now) {
        Ok(at) => (at.map(|(t, _)| t).unwrap_or_default(), None),
        Err(why) => (
            String::new(),
            Some(format!(
                "agent-queue: {}: {}, since {why}",
                i.slug,
                if own {
                    "proves_at counts at most a day past this close"
                } else {
                    "proves_at not set"
                }
            )),
        ),
    }
}

/// When a red alert item's alert can first read the fix, and what that time is: its CronJob's next run (next_run), else
/// `now` plus the longest range window its rule counts (rule_window), as a pre-fix event stays in that window until it
/// ages out. 2026-12-30 (ar-12424): CoreHostRoom's `increase(node_vmstat_oom_kill[1h])` held an 18:21Z kill past the
/// 18:47Z merge until 19:21Z, and triage reopened the closed fix at 19:03Z. Ok(None) for no red alert, or one held by
/// neither; Err why when Prometheus could not be read.
fn alert_clears(
    i: &Red,
    p: &dyn Progs,
    now: i64,
) -> Result<Option<(String, &'static str)>, String> {
    if !has_word(&i.tags, "red") || !has_word(&i.tags, "alert") {
        return Ok(None);
    }
    match next_run(i, p) {
        Ok(Some(at)) => return Ok(Some((at, "its CronJob's next run"))),
        Err(job) => return Err(format!("Prometheus could not be asked whether {job} is a CronJob: if it is, triage may queue its red again before its next run")),
        Ok(None) => {}
    }
    let Some(alert) = alert_name(&i.title) else {
        return Ok(None);
    };
    let doc = p
        .rules(alert)
        .and_then(|out| fleet_base::json::parse(&out))
        .ok_or_else(|| format!("Prometheus could not be asked for {alert}'s rule: if it counts a range window, triage may queue its red again before that window ages out"))?;
    let w = rule_window(&doc, alert);
    Ok((w > 0).then(|| {
        (
            clock::utc_z(now + w),
            "once its rule's range window ages out",
        )
    }))
}

/// The longest range window, in seconds, of the alerting rules named `alert` in a rules API answer; 0 for none.
fn rule_window(doc: &Value, alert: &str) -> i64 {
    let groups = doc.at("data").at("groups");
    groups
        .items()
        .iter()
        .flat_map(|g| g.at("rules").items().iter())
        .filter(|r| {
            r.at("type").as_str() == Some("alerting") && r.at("name").as_str() == Some(alert)
        })
        .filter_map(|r| r.at("query").as_str().map(longest_range))
        .max()
        .unwrap_or(0)
}

/// The longest `[<duration>]` or subquery `[<duration>:<step>]` in a PromQL expr, in seconds; a bracket that holds no
/// duration (a regex's `[a-z]`) counts for nothing.
fn longest_range(expr: &str) -> i64 {
    expr.split('[')
        .skip(1)
        .filter_map(|r| prom_secs(r.split(']').next()?.split(':').next()?.trim()))
        .max()
        .unwrap_or(0)
}

/// A Prometheus duration (`1h`, `1h30m`, `500ms`) in whole seconds; None for anything else.
fn prom_secs(d: &str) -> Option<i64> {
    let (mut rest, mut secs) = (d, 0);
    if rest.is_empty() {
        return None;
    }
    while !rest.is_empty() {
        let n = rest
            .find(|c: char| !c.is_ascii_digit())
            .filter(|&n| n > 0)?;
        let v: i64 = rest[..n].parse().ok()?;
        rest = &rest[n..];
        let u = rest
            .find(|c: char| c.is_ascii_digit())
            .unwrap_or(rest.len());
        secs += match &rest[..u] {
            "y" => v * 365 * 86400,
            "w" => v * 7 * 86400,
            "d" => v * 86400,
            "h" => v * 3600,
            "m" => v * 60,
            "s" => v,
            "ms" => v / 1000,
            _ => return None,
        };
        rest = &rest[u..];
    }
    Some(secs)
}

/// When the CronJob a red alert item is about has made its next run, as proves_at: takes it: its next schedule time, plus the
/// median length of its runs when Prometheus holds any, since the alert clears on a run's success and some run for two
/// hours (forgejo-backup-pull). A next schedule time in the past is a run the controller missed (HomelabCronJobNotScheduling
/// fires on one), and it starts that run as soon as it can, so it counts from now; a job past its startingDeadlineSeconds
/// waits for its next schedule instead, which no metric gives, so there its fixer sets proves_at:. A run that starts after the merge but before its deploy is taken as that run, though it
/// runs the old code: no metric gives the run after next. The title names no kind or namespace, so a subject that only
/// shares a CronJob's name takes that job's run. Ok(None) when the alert's subject is no CronJob, Err the
/// subject when Prometheus could not be read.
fn next_run(i: &Red, p: &dyn Progs) -> Result<Option<String>, String> {
    let Some(job) = alert_subject(&i.title) else {
        return Ok(None);
    };
    // An alert on one Job names the Job: its CronJob's name, then the run's minute since the epoch (8 digits), which a
    // host's number (deskslim-1) is not. One on the Job's pod adds the pod's own suffix.
    let run_no = |r: &str| r.len() >= 8 && r.bytes().all(|b| b.is_ascii_digit());
    let of_job = |j: &str| {
        let (cron, run) = j.rsplit_once('-')?;
        (!cron.is_empty() && run_no(run)).then_some(cron.len())
    };
    let of_pod = || of_job(job.rsplit_once('-')?.0);
    let cron = &job[..of_job(job).or_else(of_pod).unwrap_or(job.len())];
    // min: of two namespaces' jobs of one name the earlier, as a hold too long hides a fix that failed.
    let runs = format!("{{job_name=~\"{cron}-[0-9]+\"}}");
    let query = format!("clamp_min(min(kube_cronjob_next_schedule_time{{cronjob=\"{cron}\"}}), time()) + (quantile(0.5, kube_job_status_completion_time{runs} - kube_job_status_start_time{runs}) or vector(0))");
    let doc = p
        .prom(&query)
        .and_then(|out| fleet_base::json::parse(&out))
        .ok_or(job)?;
    let Value::Arr(series) = doc.at("data").at("result") else {
        return Err(job.into());
    };
    let at = series
        .first()
        .and_then(|s| s.at("value").items().get(1)?.as_str()?.parse::<f64>().ok());
    Ok(at.map(|t| clock::utc_z(t as i64)))
}

/// The alert name of an alert item's title, `<type>(<area>): <AlertName> ...`; None for one that is no rule name.
fn alert_name(title: &str) -> Option<&str> {
    let name = title.split_once(": ")?.1.split_whitespace().next()?;
    let ok = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b':';
    (name.starts_with(|c: char| c.is_ascii_alphabetic()) && name.bytes().all(ok)).then_some(name)
}

/// The subject of an alert item's title, `<type>(<area>): <AlertName> <subject> firing ...`, without the kind triage
/// puts after a slash; None for one that is no Kubernetes name.
fn alert_subject(title: &str) -> Option<&str> {
    let subject = title.split_once(": ")?.1.split_whitespace().nth(1)?;
    let name = subject.split('/').next()?;
    let ok = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.';
    (name.starts_with(|c: char| c.is_ascii_alphanumeric()) && name.bytes().all(ok)).then_some(name)
}

/// The three checks, watch, unit, cause: the exit and the stderr lines.
fn check(i: &Red, p: &dyn Progs, causes: &Causes) -> (i32, Vec<String>) {
    let mut said = Vec::new();
    for rc in [watch_check(i, p, &mut said), unit_check(i, p, &mut said)] {
        if rc != 0 {
            return (rc, said);
        }
    }
    (cause_check(i, p, causes, &mut said), said)
}

/// The unit check: a red item for a failed unit is refused while systemctl still lists the unit as failed.
fn unit_check(i: &Red, p: &dyn Progs, said: &mut Vec<String>) -> i32 {
    let Some(u) = item_unit(&i.tags, &i.title) else {
        return 0;
    };
    match unit_held(p, u) {
        Ok(None) => 0,
        Err(why) => {
            said.push(format!("agent-queue: {why}"));
            0
        }
        Ok(Some(why)) => {
            let slug = i.slug;
            said.push(format!("agent-queue: {slug} is a red item for unit {u}, and done ok would say that red is gone: {why}. Start it again once its fix is live (systemctl --user start {u}) and close it once it no longer reads failed, or leave it in review (agent-queue move {slug} review) until then"));
            // gate: aq-unit-close
            EX_WATCH_OPEN
        }
    }
}

fn watch_check(i: &Red, p: &dyn Progs, said: &mut Vec<String>) -> i32 {
    let Some(w) = item_watch(&i.tags, &i.title) else {
        return 0;
    };
    if let Some(r) = route_owned(p, &w) {
        said.push(format!(
            "agent-queue: watch {w} routes to {r}, so its close is not probed"
        ));
        return 0;
    }
    let (rc, out) = probe(p, "recheck", &w, "", errored(&i.title));
    if rc == EX_TEMPFAIL {
        said.push(format!("agent-queue: {out}"));
        return EX_TEMPFAIL;
    }
    if rc == 0 {
        if !out.ends_with(" OK") {
            said.push(format!("agent-queue: {out}"));
        }
        return 0;
    }
    let slug = i.slug;
    said.push(format!("agent-queue: {slug} is a red item for watch {w}, and done ok would say that red is gone: {out}. Land its fix with agent-land <N>, which resolves the watch with the PR and closes the item once it reads OK; a PR that fixed one KPI of a many-KPI watch leaves the item in review (agent-queue move {slug} review) until the watch reads OK"));
    // gate: aq-watch-close
    EX_WATCH_OPEN
}

fn cause_check(i: &Red, p: &dyn Progs, causes: &Causes, said: &mut Vec<String>) -> i32 {
    let cs = cause_needs(i);
    if cs.is_empty() {
        return 0;
    }
    let slug = i.slug;
    let Some(out) = red_causes(p, causes) else {
        said.push(format!("agent-queue: {slug}'s cause {} not checked (fleet-triage triage --causes could not be read)", cs.join(" ")));
        return 0;
    };
    let Some(c) = listed(&out, &cs) else {
        return 0;
    };
    let at = match alert_clears(i, p, clock::now()) {
        Ok(Some((at, what))) => format!("{at}, {what}"),
        _ => "<UTC, e.g. 2026-11-22T12:00:00Z>".into(),
    };
    said.push(format!("agent-queue: {slug} is a red item whose cause {c} triage still lists, and done ok with no merge would say that red is gone. Set when its probe can first read the fix (agent-queue set {slug} proves_at={at}) and close it again, or leave it in review (agent-queue move {slug} review) until the red clears"));
    // gate: aq-red-close
    EX_WATCH_OPEN
}

/// The first of `cs` the list names: each line's words before its first tab, in order.
fn listed(out: &str, cs: &[String]) -> Option<String> {
    out.lines().find_map(|l| {
        let tags = l.split('\t').next().unwrap_or("");
        tags.split_whitespace().find_map(|w| {
            let c = w.strip_prefix("cause:")?;
            cs.iter().any(|x| x == c).then(|| c.to_string())
        })
    })
}

/// item_watch: the watch name of a `red` item for a Sentinel watch (key_watch of its title), else none.
fn item_watch(tags: &str, title: &str) -> Option<String> {
    if !has_word(tags, "red") {
        return None;
    }
    key_watch(&Ere::new(WATCH_KEY_ERE), title).filter(|w| !w.is_empty())
}

/// item_unit: the unit of a `red` item for triage's fix(unit) row, whose title is `fix(unit): <unit> failed...`
/// (bench/triage.rs unit_rows), else none.
fn item_unit<'a>(tags: &str, title: &'a str) -> Option<&'a str> {
    if !has_word(tags, "red") {
        return None;
    }
    title.strip_prefix("fix(unit): ")?.split_whitespace().next()
}

/// unit_held: why the close of unit `u`'s red is held while systemctl lists `u` as failed, Ok(None) once it does not,
/// Err the note when the list cannot be read (the close goes on).
fn unit_held(p: &dyn Progs, u: &str) -> Result<Option<String>, String> {
    let list = p.failed_units().ok_or_else(|| {
        format!("unit {u} not checked (systemctl --user cannot list the failed units)")
    })?;
    Ok(crate::failed_units::result_of(&list, u)
        .map(|res| format!("systemctl --user still lists unit {u} as failed ({res})")))
}

/// errored: whether a red item's title is a watch's ERROR row (routes::watch_error_title), `check(watch): <w> errored
/// since <day>`: its probe could not run, and a probe that runs again clears it, whatever it reads.
fn errored(title: &str) -> bool {
    is_error_key(title)
}

/// json_errored: errored of a queue item's JSON title, for watch_close_held.
pub(crate) fn json_errored(item: &Value) -> bool {
    errored(&json_red(item).1)
}

/// The state the loop's recheck (which resolve ends with) printed for `w` in `out`, its last `<w> <state>` line
/// (`printf '%-28s %s'`), else none.
fn loop_state<'a>(out: &'a str, w: &str) -> Option<&'a str> {
    out.lines().rev().find_map(|l| {
        let mut f = l.split_whitespace();
        (f.next() == Some(w)).then(|| f.next()).flatten()
    })
}

/// json_watch: item_watch of a queue item's JSON: its tags, and its title or else its task's first line.
pub(crate) fn json_watch(item: &Value) -> Option<String> {
    let (tags, title) = json_red(item);
    item_watch(&tags, &title)
}

/// A queue item JSON's tags, and its title or else its task's first line: what item_watch reads.
fn json_red(item: &Value) -> (String, String) {
    let tags = text(item, "tags");
    let title = if item.at("title").truthy() {
        item.at("title").text()
    } else {
        let task = item.at("task").as_str().unwrap_or("");
        task.split('\n').next().unwrap_or("").to_string()
    };
    (tags, title)
}

/// A JSON item's field as text, `// ""` in jq: empty when absent, null or false.
fn text(item: &Value, k: &str) -> String {
    if item.at(k).truthy() {
        item.at(k).text()
    } else {
        String::new()
    }
}

/// Where Sentinel keeps each watch's `<w>.state` and `<w>.lastrun`: SENTINEL_STATE, else the watch-companion
/// state dir.
pub(crate) fn sentinel_state() -> PathBuf {
    match std::env::var_os("SENTINEL_STATE").filter(|v| !v.is_empty()) {
        Some(d) => PathBuf::from(d),
        None => agent_core::paths::home_or_empty().join(".local/state/watch-companion"),
    }
}

/// watch_close_held: true while watch `w` would refuse its red item's close: its state reads TRIP or ERROR (a probe
/// that errors refuses it too; only ERROR for an `errored` item, whose probe reading again clears it), from a run at or after `epoch` when one is given, and triage routes it to neither
/// `alert` nor `owned:` and no owner holds it in quarantine. A trip older than `epoch` is the one a fix already
/// answered.
pub(crate) fn watch_close_held(
    p: &dyn Progs,
    st: &Path,
    w: &str,
    errored: bool,
    epoch: &str,
) -> bool {
    let read =
        |ext: &str| std::fs::read_to_string(st.join(format!("{w}.{ext}"))).unwrap_or_default();
    let held: &[&str] = if errored {
        &["ERROR"]
    } else {
        &["TRIP", "ERROR"]
    };
    if !held.contains(&read("state").trim_end_matches('\n')) {
        return false;
    }
    if !epoch.is_empty() {
        let num = |s: &str| {
            (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
                .then(|| s.parse::<u128>().ok())
                .flatten()
        };
        match (num(read("lastrun").trim_end_matches('\n')), num(epoch)) {
            (Some(at), Some(e)) if at >= e => {}
            _ => return false,
        }
    }
    route_owned(p, w).is_none() && quarantine(p, w).is_none()
}

/// cause_needs of a queue item's JSON: the red-cause-needs op, which causes_file reads for fleet-dispatch's reap closes.
fn json_cause_needs(j: &Value) -> Vec<String> {
    let (tags, title) = json_red(j);
    cause_needs(&Red {
        slug: "",
        tags,
        title,
        merged: text(j, "merged"),
        proves_at: text(j, "proves_at"),
    })
}

/// red_cause_needs: each cause: tag of a red item with no watch, merge or proves_at; nothing for any other item.
fn cause_needs(i: &Red) -> Vec<String> {
    let bare =
        item_watch(&i.tags, &i.title).is_none() && i.merged.is_empty() && i.proves_at.is_empty();
    if !has_word(&i.tags, "red") || !bare {
        return Vec::new();
    }
    i.tags
        .split_whitespace()
        .filter_map(|w| w.strip_prefix("cause:"))
        .filter(|c| !c.is_empty())
        .map(String::from)
        .collect()
}

/// red_causes: the causes triage would queue now, `<tags> TAB <key>` a line; none when no fleet-triage is here,
/// or the read fails or outlasts the bound.
fn red_causes(p: &dyn Progs, causes: &Causes) -> Option<String> {
    if !causes.file.is_empty() {
        let text = std::fs::read_to_string(&causes.file).ok()?;
        return Some(text.trim_end_matches('\n').to_string());
    }
    if !p.on_path("fleet-triage") {
        return None;
    }
    let args = [causes.secs.as_str(), "fleet-triage", "triage", "--causes"];
    let (rc, out) = p.run("timeout", &args, false);
    (rc == 0).then_some(out)
}

/// watch_route_owned: the route when triage sends the watch's red to `alert` or `owned:<row>`; none for any
/// other route, and when fleet-triage cannot say, so the probe decides.
fn route_owned(p: &dyn Progs, w: &str) -> Option<String> {
    let (rc, out) = p.run(
        "fleet-triage",
        &["triage", "--route", &format!("watch {w}")],
        false,
    );
    if rc != 0 {
        return None;
    }
    let r = out
        .split('\n')
        .map(|l| l.split('\t').nth(1).unwrap_or(l))
        .collect::<Vec<_>>()
        .join("\n");
    let owned = owned_route(&r);
    owned.then_some(r)
}

/// watch_quarantine: `(owner, until)` while a quarantine with an owner holds the watch; none otherwise and when
/// the loop cannot say.
fn quarantine(p: &dyn Progs, w: &str) -> Option<(String, String)> {
    let (rc, out) = p.run("watch-companion-loop", &["quarantined"], false);
    if rc != 0 {
        return None;
    }
    out.lines().find_map(|l| {
        let f: Vec<&str> = l.split('\t').collect();
        let owner = f.get(2).copied().unwrap_or("");
        (f[0] == w && !owner.is_empty() && owner != "-").then(|| {
            (
                owner.to_string(),
                f.get(1).copied().unwrap_or("").to_string(),
            )
        })
    })
}

/// watch_probe: `watch-companion-loop <verb> <w> [--pr <pr>]` read as one line: 0 OK, not known here, no loop on
/// PATH or quarantined under an owner; 75 the loop's lock was busy; 1 it still trips or the call failed. A `pr`
/// (agent-land's resolve) goes to the loop, which records its merge as the fix watermark. For an `errored` item a TRIP
/// reads 0 too: its red is the probe failing to run, and the trip is a row of its own (ar-11580, ar-12843).
fn probe(p: &dyn Progs, verb: &str, w: &str, pr: &str, errored: bool) -> (i32, String) {
    if !p.on_path("watch-companion-loop") {
        return (
            0,
            format!("watch: {w} not checked (no watch-companion-loop on PATH)"),
        );
    }
    let mut args = vec![verb, w];
    if !pr.is_empty() {
        args.extend(["--pr", pr]);
    }
    let (rc, out) = p.run("watch-companion-loop", &args, true);
    let last = last_line(&out);
    match rc {
        0 => (0, format!("watch: {w} OK")),
        2 if out.contains(&format!("no watch named {w}")) => (
            0,
            format!("watch: {w} not known here (exit 2), skipping probe check"),
        ),
        2 => (1, format!("watch-companion-loop {verb} {w}: {last}")),
        EX_TEMPFAIL => (
            EX_TEMPFAIL,
            format!("watch-companion-loop {verb} {w} could not take the lock (exit 75); re-run"),
        ),
        1 if errored && loop_state(&out, w).is_some_and(|st| st.starts_with("TRIP")) => (
            0,
            format!("watch: {w} reads again (TRIP on {verb}), so its errored-since red is gone; the trip is a row of its own"),
        ),
        _ => {
            let trips = rc == 1 && (out.contains("TRIP") || out.contains("ERROR"));
            if let Some((owner, until)) = trips.then(|| quarantine(p, w)).flatten() {
                return (0, format!("watch: {w} still trips on {verb}, quarantined under {owner} until {until}, so its close is not probed"));
            }
            let tail = if out.is_empty() {
                String::new()
            } else {
                format!(": {last}")
            };
            (
                1,
                format!("watch {w} did not read OK on {verb} (exit {rc}){tail}"),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// Programs by rule: the first `(substring of "prog args", rc, out)` that matches answers; none on PATH
    /// unless named in `path`.
    struct Fake {
        path: Vec<&'static str>,
        rules: Vec<(&'static str, i32, &'static str)>,
        calls: RefCell<Vec<String>>,
    }

    impl Progs for Fake {
        fn on_path(&self, prog: &str) -> bool {
            self.path.contains(&prog)
        }
        fn run(&self, prog: &str, args: &[&str], _merged: bool) -> (i32, String) {
            let line = format!("{prog} {}", args.join(" "));
            self.calls.borrow_mut().push(line.clone());
            self.rules
                .iter()
                .find(|(s, _, _)| line.contains(s))
                .map_or((127, String::new()), |(_, rc, out)| (*rc, out.to_string()))
        }
        fn prom(&self, query: &str) -> Option<String> {
            let (rc, out) = self.run("prom", &[query], false);
            (rc == 0).then_some(out)
        }
        fn rules(&self, alert: &str) -> Option<String> {
            let (rc, out) = self.run("rules", &[alert], false);
            (rc == 0).then_some(out)
        }
        fn failed_units(&self) -> Option<String> {
            let (rc, out) = self.run("failed-units", &[], false);
            (rc == 0).then_some(out)
        }
    }

    fn fake(path: &[&'static str], rules: &[(&'static str, i32, &'static str)]) -> Fake {
        Fake {
            path: path.to_vec(),
            rules: rules.to_vec(),
            calls: RefCell::new(Vec::new()),
        }
    }

    fn red(tags: &str, title: &str) -> Red<'static> {
        Red {
            slug: "fix-w",
            tags: tags.into(),
            title: title.into(),
            merged: String::new(),
            proves_at: String::new(),
        }
    }

    fn no_file() -> Causes {
        Causes {
            file: String::new(),
            secs: "60".into(),
        }
    }

    const WATCH: &str = "check(watch): gw-errors tripped";

    #[test]
    fn a_watch_that_still_trips_refuses_the_close() {
        let p = fake(
            &["watch-companion-loop"],
            &[("recheck gw-errors", 1, "gw-errors TRIP\n5xx 12")],
        );
        let (rc, said) = check(&red("red", WATCH), &p, &no_file());
        assert_eq!(rc, EX_WATCH_OPEN);
        assert!(
            said[0].contains("watch gw-errors did not read OK on recheck (exit 1): 5xx 12"),
            "{said:?}"
        );
        assert!(said[0].starts_with("agent-queue: fix-w is a red item for watch gw-errors"));
    }

    #[test]
    fn an_errored_item_closes_once_its_probe_reads_again_even_as_a_trip() {
        const ERRORED: &str = "check(watch): pr-blocked errored since 2026-12-31";
        let trip = fake(
            &["watch-companion-loop"],
            &[("recheck pr-blocked", 1, "pr-blocked                   TRIP")],
        );
        let (rc, said) = check(&red("red watch", ERRORED), &trip, &no_file());
        assert_eq!(rc, 0, "{said:?}");
        assert!(
            said[0].contains("watch: pr-blocked reads again (TRIP on recheck)"),
            "{said:?}"
        );
        let error = fake(
            &["watch-companion-loop"],
            &[(
                "recheck pr-blocked",
                1,
                "pr-blocked                   ERROR",
            )],
        );
        assert_eq!(
            check(&red("red watch", ERRORED), &error, &no_file()).0,
            EX_WATCH_OPEN
        );
        // A tripped item still waits for OK: its trip is the red.
        let tripped = "check(watch): pr-blocked tripped since 2026-12-31";
        assert_eq!(
            check(&red("red watch", tripped), &trip, &no_file()).0,
            EX_WATCH_OPEN
        );
    }

    #[test]
    fn ok_unknown_quarantined_routed_or_no_loop_let_it_through() {
        let ok = fake(&["watch-companion-loop"], &[("recheck", 0, "")]);
        assert_eq!(check(&red("red", WATCH), &ok, &no_file()), (0, vec![]));
        let unknown = fake(
            &["watch-companion-loop"],
            &[("recheck", 2, "no watch named gw-errors")],
        );
        let (rc, said) = check(&red("red", WATCH), &unknown, &no_file());
        assert_eq!((rc, said[0].contains("not known here (exit 2)")), (0, true));
        let q = fake(
            &["watch-companion-loop"],
            &[
                ("recheck", 1, "TRIP"),
                (
                    "quarantined",
                    0,
                    "other\tx\tme\ngw-errors\t2026-12-20\tagent-9\twhy",
                ),
            ],
        );
        let (rc, said) = check(&red("red", WATCH), &q, &no_file());
        assert_eq!(rc, 0);
        assert!(said[0]
            .ends_with("quarantined under agent-9 until 2026-12-20, so its close is not probed"));
        let routed = fake(
            &["watch-companion-loop"],
            &[("--route", 0, "watch gw-errors\towned:ar-1")],
        );
        let (rc, said) = check(&red("red", WATCH), &routed, &no_file());
        assert_eq!(
            (rc, said[0].as_str()),
            (
                0,
                "agent-queue: watch gw-errors routes to owned:ar-1, so its close is not probed"
            )
        );
        let none = fake(&[], &[]);
        let (rc, said) = check(&red("red", WATCH), &none, &no_file());
        assert_eq!(
            (rc, said[0].contains("no watch-companion-loop on PATH")),
            (0, true)
        );
    }

    #[test]
    fn a_busy_loop_lock_is_tempfail() {
        let p = fake(&["watch-companion-loop"], &[("recheck", 75, "")]);
        let (rc, said) = check(&red("red", WATCH), &p, &no_file());
        assert_eq!(rc, EX_TEMPFAIL);
        assert!(said[0].ends_with("could not take the lock (exit 75); re-run"));
    }

    #[test]
    fn a_cause_triage_still_lists_refuses_unless_merged_or_proves_at() {
        let p = fake(
            &["fleet-triage"],
            &[(
                "--causes",
                0,
                "red cause:unit-x other\tkey\nred cause:runner-y\tk2",
            )],
        );
        let item = red("red cause:runner-y", "runner y down");
        let (rc, said) = check(&item, &p, &no_file());
        assert_eq!(rc, EX_WATCH_OPEN);
        assert!(said[0].starts_with(
            "agent-queue: fix-w is a red item whose cause runner-y triage still lists"
        ));
        assert_eq!(
            p.calls.borrow()[0],
            "timeout 60 fleet-triage triage --causes"
        );
        let proven = Red {
            proves_at: "2026-12-19T00:00:00Z".into(),
            ..red("red cause:runner-y", "t")
        };
        assert_eq!(check(&proven, &p, &no_file()), (0, vec![]));
        let gone = red("red cause:gone-z", "t");
        assert_eq!(check(&gone, &p, &no_file()), (0, vec![]));
        assert_eq!(
            check(&red("cause:runner-y", "t"), &p, &no_file()),
            (0, vec![])
        );
    }

    const UNIT: &str = "fix(unit): git-sync-notes.service failed: exit-code";
    const FAILED: &str =
        "other.timer\tdone\tloaded\tno\ngit-sync-notes.service\texit-code\tloaded\tno\n";

    #[test]
    fn a_unit_red_closes_only_once_its_unit_is_not_failed() {
        // ar-13034: merged, so the cause check passes; the unit still failed refuses.
        let item = Red {
            merged: "abc".into(),
            ..red("red cause:c9", UNIT)
        };
        let failed = fake(&[], &[("failed-units", 0, FAILED)]);
        let (rc, said) = check(&item, &failed, &no_file());
        assert_eq!(rc, EX_WATCH_OPEN);
        assert!(
            said[0].starts_with("agent-queue: fix-w is a red item for unit git-sync-notes.service, and done ok would say that red is gone: systemctl --user still lists unit git-sync-notes.service as failed (exit-code)."),
            "{said:?}"
        );
        // The same item closes once the unit is off the list.
        let cleared = fake(
            &[],
            &[("failed-units", 0, "other.timer\tdone\tloaded\tno\n")],
        );
        assert_eq!(check(&item, &cleared, &no_file()), (0, vec![]));
        // A list that cannot be read is said and lets the close through.
        let unread = fake(&[], &[("failed-units", 1, "")]);
        assert_eq!(
            check(&item, &unread, &no_file()),
            (0, vec!["agent-queue: unit git-sync-notes.service not checked (systemctl --user cannot list the failed units)".to_string()])
        );
        // NEGATIVE CONTROL: no red tag, or a red of another kind, never reads the list.
        let quiet = fake(&[], &[("failed-units", 0, FAILED)]);
        assert_eq!(
            check(&red("cleanup", UNIT), &quiet, &no_file()),
            (0, vec![])
        );
        let runner = Red {
            merged: "abc".into(),
            ..red("red cause:c9", "fix(runner): git-sync-notes is STALLED")
        };
        assert_eq!(check(&runner, &quiet, &no_file()), (0, vec![]));
        assert!(quiet.calls.borrow().is_empty());
    }

    #[test]
    fn the_watch_gate_refuses_a_unit_red_while_its_unit_is_failed() {
        let failed = fake(&[], &[("failed-units", 0, FAILED)]);
        let (why, _) = gate("red", UNIT, "o/r#42", &failed);
        assert_eq!(
            why.as_deref(),
            Some("systemctl --user still lists unit git-sync-notes.service as failed (exit-code)")
        );
        let cleared = fake(&[], &[("failed-units", 0, "")]);
        assert_eq!(gate("red", UNIT, "o/r#42", &cleared), (None, vec![]));
        let unread = fake(&[], &[("failed-units", 1, "")]);
        assert_eq!(
            gate("red", UNIT, "o/r#42", &unread),
            (None, vec![Said::Err("agent-land: unit git-sync-notes.service not checked (systemctl --user cannot list the failed units)".into())])
        );
    }

    const NEXT: &str =
        r#"{"status":"success","data":{"result":[{"metric":{},"value":[1,"1797996000"]}]}}"#;
    const NO_SERIES: &str = r#"{"status":"success","data":{"result":[]}}"#;
    const NO_RULES: &str = r#"{"status":"success","data":{"groups":[]}}"#;
    /// 2027-01-01T00:00:00Z, the close's `now`.
    const NOW: i64 = 1_798_761_600;

    fn alert(title: &str, merged: &str) -> Red<'static> {
        Red {
            merged: merged.into(),
            ..red("red alert cause:c1", title)
        }
    }

    #[test]
    fn a_cronjob_alerts_close_takes_the_jobs_next_run() {
        let p = fake(
            &[],
            &[
                ("cronjob=\"pg-backup\"", 0, NEXT),
                ("prom", 0, NO_SERIES),
                ("rules ", 0, NO_RULES),
            ],
        );
        let at = |i: &Red| close_run(i, &p, NOW);
        let set = || ("2026-12-23T03:20:00Z".to_string(), None);
        let none = || (String::new(), None);
        for title in [
            "check(alert): WorkloadCpuOverRequest pg-backup firing since 2026-12-19",
            "check(telemetry): HomelabCronJobFailed pg-backup/walk firing",
            "check(alert): KubeJobFailed pg-backup-29966600 firing",
            "check(alert): KubePodNotReady pg-backup-29966600-x7k2p firing",
            "check(alert): KubePodNotReady pg-backup-29966600-24789 firing",
        ] {
            assert_eq!(at(&alert(title, "abc")), set(), "{title}");
        }
        assert_eq!(
            p.calls.borrow()[2],
            "prom clamp_min(min(kube_cronjob_next_schedule_time{cronjob=\"pg-backup\"}), time()) + (quantile(0.5, kube_job_status_completion_time{job_name=~\"pg-backup-[0-9]+\"} - kube_job_status_start_time{job_name=~\"pg-backup-[0-9]+\"}) or vector(0))"
        );
        // A subject that is no CronJob has no series, and these rules count no range window.
        assert_eq!(
            at(&alert("check(alert): NodeDown pg-backup2 firing", "abc")),
            none()
        );
        // A host's number is no run's, so the host is not read as the CronJob pg-backup.
        assert_eq!(
            at(&alert("check(alert): NodeDown pg-backup-1 firing", "abc")),
            none()
        );
        // A fixer's own proves_at: is held in full up to the run, merged or not (causes.rs settling).
        let title = "check(alert): X pg-backup firing";
        let own = |merged: &str| Red {
            proves_at: "2026-12-22T04:00:00Z".into(),
            ..alert(title, merged)
        };
        assert_eq!((at(&own("abc")), at(&own(""))), (set(), set()));
        // Never asked: no fix claimed or no alert.
        p.calls.borrow_mut().clear();
        assert_eq!(at(&alert(title, "")), none());
        let runner = Red {
            merged: "abc".into(),
            ..red("red cause:c1", title)
        };
        assert_eq!(at(&runner), none());
        assert!(p.calls.borrow().is_empty());
        // A subject that is no Kubernetes name is no CronJob, so only its rule is asked.
        assert_eq!(at(&alert("check(alert): X - firing", "abc")), none());
        assert_eq!(at(&alert("check(alert): X a\"} firing", "abc")), none());
        assert_eq!(*p.calls.borrow(), ["rules X", "rules X"]);
    }

    /// CoreHostRoom's rule as the rules API lists it, beside a rule of another name with a longer window.
    const OOM_RULES: &str = r#"{"status":"success","data":{"groups":[{"name":"host","rules":[
        {"type":"alerting","name":"CoreHostRoom","query":"increase(node_vmstat_oom_kill{instance=~\"[a-z].*\"}[1h]) > 0 or max_over_time(node_load1[20m:1m]) > 8"},
        {"type":"alerting","name":"CoreHostDisk","query":"increase(x[7d]) > 0"},
        {"type":"recording","name":"CoreHostRoom","query":"sum(y[2d])"}]}]}}"#;

    #[test]
    fn a_merged_alerts_close_takes_its_rules_range_window() {
        // ar-12424: a merged fix of CoreHostRoom (increase(...[1h])) was reopened at TRIAGE_WATCH_AFTER, 16 min after
        // the merge, while the 1h window still held its pre-fix kill. The close now stamps the window's end; that it
        // holds triage past the 30m mark is causes.rs a_closed_fix_stands_until_its_patience_past_its_proves_at.
        let p = fake(&[], &[("prom", 0, NO_SERIES), ("rules ", 0, OOM_RULES)]);
        let title = "fix(telemetry): CoreHostRoom asus-laptop firing reason=oom";
        let hour = clock::utc_z(NOW + 3600);
        assert_eq!(close_run(&alert(title, "abc"), &p, NOW), (hour, None));
        assert_eq!(p.calls.borrow().last().unwrap(), "rules CoreHostRoom");
        // The longest window of the rule named, not of its neighbours; one with none stamps nothing.
        let disk = "fix(telemetry): CoreHostDisk asus-laptop firing";
        assert_eq!(
            close_run(&alert(disk, "abc"), &p, NOW).0,
            clock::utc_z(NOW + 7 * 86400)
        );
        let other = "fix(telemetry): NodeDown asus-laptop firing";
        assert_eq!(
            close_run(&alert(other, "abc"), &p, NOW),
            (String::new(), None)
        );
        // An unmerged close's refusal names the same time.
        let p = fake(
            &["fleet-triage"],
            &[
                ("--causes", 0, "red alert cause:c1\tk"),
                ("prom", 0, NO_SERIES),
                ("rules ", 0, OOM_RULES),
            ],
        );
        let (_, said) = check(&alert(title, ""), &p, &no_file());
        assert!(said[0].contains("proves_at=20"), "{said:?}");
        assert!(
            said[0].contains(", once its rule's range window ages out)"),
            "{said:?}"
        );
        // Rules that cannot be read are said, and set nothing.
        let p = fake(&[], &[("prom", 0, NO_SERIES)]);
        let (at, said) = close_run(&alert(title, "abc"), &p, NOW);
        assert_eq!(at, "");
        assert!(said.unwrap().starts_with("agent-queue: fix-w: proves_at not set, since Prometheus could not be asked for CoreHostRoom's rule"));
    }

    #[test]
    fn a_range_is_a_prometheus_duration_and_anything_else_counts_for_nothing() {
        for (expr, secs) in [
            ("rate(x[5m])", 300),
            ("rate(x[1h30m]) / rate(y[90s])", 5400),
            ("max_over_time(x[2d:5m])", 172800),
            ("x{a=~\"[0-9]+\"}", 0),
            ("x[1w] or y[500ms]", 604800),
            ("x[5q]", 0),
            ("x", 0),
        ] {
            assert_eq!(longest_range(expr), secs, "{expr}");
        }
    }

    #[test]
    fn an_unread_prometheus_is_said_and_sets_nothing() {
        for out in [vec![], vec![("prom", 0, "{}")]] {
            for (own, what) in [
                ("", "proves_at not set"),
                (
                    "2026-12-29T04:00:00Z",
                    "proves_at counts at most a day past this close",
                ),
            ] {
                let item = Red {
                    proves_at: own.into(),
                    ..alert("check(alert): X pg-backup firing", "abc")
                };
                let (at, said) = close_run(&item, &fake(&[], &out), NOW);
                assert_eq!(at, "");
                assert!(said.unwrap().starts_with(&format!("agent-queue: fix-w: {what}, since Prometheus could not be asked whether pg-backup is a CronJob")));
            }
        }
    }

    #[test]
    fn an_unmerged_cronjob_alerts_refusal_names_the_jobs_next_run() {
        let p = fake(
            &["fleet-triage"],
            &[("--causes", 0, "red alert cause:c1\tk"), ("prom", 0, NEXT)],
        );
        let (rc, said) = check(
            &alert("check(alert): X pg-backup firing", ""),
            &p,
            &no_file(),
        );
        assert_eq!(rc, EX_WATCH_OPEN);
        assert!(
            said[0].contains(
                "agent-queue set fix-w proves_at=2026-12-23T03:20:00Z, its CronJob's next run)"
            ),
            "{said:?}"
        );
    }

    #[test]
    fn an_unread_cause_list_says_so_and_lets_it_through() {
        let p = fake(&[], &[]);
        let (rc, said) = check(&red("red cause:a cause:b", "t"), &p, &no_file());
        assert_eq!(rc, 0);
        assert_eq!(said, ["agent-queue: fix-w's cause a b not checked (fleet-triage triage --causes could not be read)"]);
        let s = fleet_base::test_util::Scratch::new("redclose-causes");
        let file = s.0.join("causes");
        fleet_base::test_util::write(&file, "red cause:a\tk\n");
        let from_file = Causes {
            file: file.to_string_lossy().into_owned(),
            secs: "60".into(),
        };
        assert_eq!(
            check(&red("red cause:a", "t"), &p, &from_file).0,
            EX_WATCH_OPEN
        );
        assert!(
            p.calls.borrow().is_empty(),
            "the file is read instead of triage"
        );
    }

    #[test]
    fn json_watch_reads_tags_and_the_title_or_the_tasks_first_line() {
        let item = |j: &str| fleet_base::json::parse(j).unwrap();
        let titled = item(r#"{"tags":"red watch","title":"check(watch): queue-starved tripped"}"#);
        assert_eq!(json_watch(&titled).as_deref(), Some("queue-starved"));
        let tasked = item(r#"{"tags":"red","task":"check(watch): gw-errors tripped\nmore"}"#);
        assert_eq!(json_watch(&tasked).as_deref(), Some("gw-errors"));
        let plain = item(r#"{"tags":"fix","title":"check(watch): queue-starved tripped"}"#);
        assert_eq!(json_watch(&plain), None);
        assert_eq!(json_watch(&item("{}")), None);
        // json_errored, which reap's and the stop note's watch_close_held read: the ERROR row's title only
        let err =
            item(r#"{"tags":"red watch","task":"check(watch): qa errored since 2026-12-31"}"#);
        assert!(json_errored(&err) && !json_errored(&titled));
    }

    #[test]
    fn item_watch_reads_either_title_shape_and_nothing_else() {
        let t = "check(watch): board-chain tripped";
        assert_eq!(
            item_watch("red watch cause:ab", t).as_deref(),
            Some("board-chain")
        );
        let row = "fix(tests): flake-json-stale flipped red 2026-11-30, expected: -";
        assert_eq!(
            item_watch("red watch", row).as_deref(),
            Some("flake-json-stale")
        );
        // NEGATIVE CONTROL: no red tag, or a title no watch red has, names nothing
        assert_eq!(item_watch("watch", t), None);
        assert_eq!(item_watch("red", "fix(hold): liveness-1 went red"), None);
    }

    #[test]
    fn a_probe_with_a_pr_hands_it_to_the_loop() {
        let p = fake(
            &["watch-companion-loop"],
            &[("resolve gw-errors --pr o/r#5", 0, "")],
        );
        assert_eq!(
            probe(&p, "resolve", "gw-errors", "o/r#5", false),
            (0, "watch: gw-errors OK".to_string())
        );
        assert_eq!(
            p.calls.borrow().as_slice(),
            ["watch-companion-loop resolve gw-errors --pr o/r#5"]
        );
        let bare = fake(&["watch-companion-loop"], &[("recheck gw-errors", 0, "")]);
        probe(&bare, "recheck", "gw-errors", "", false);
        assert_eq!(
            bare.calls.borrow().as_slice(),
            ["watch-companion-loop recheck gw-errors"]
        );
    }

    #[test]
    fn json_cause_needs_reads_a_bare_red_items_causes() {
        let item = |j: &str| fleet_base::json::parse(j).unwrap();
        let bare = item(r#"{"tags":"red cause:ab cause:cd","title":"runner down"}"#);
        assert_eq!(json_cause_needs(&bare), ["ab", "cd"]);
        let merged = item(r#"{"tags":"red cause:ab","title":"t","merged":"abc123"}"#);
        assert!(json_cause_needs(&merged).is_empty());
        let proven =
            item(r#"{"tags":"red cause:ab","title":"t","proves_at":"2026-12-20T00:00:00Z"}"#);
        assert!(json_cause_needs(&proven).is_empty());
        let watched = item(r#"{"tags":"red cause:ab","task":"check(watch): qa tripped\nmore"}"#);
        assert!(json_cause_needs(&watched).is_empty());
        let not_red = item(r#"{"tags":"cause:ab","title":"t"}"#);
        assert!(json_cause_needs(&not_red).is_empty());
    }

    fn gate(tags: &str, title: &str, pr: &str, p: &Fake) -> (Option<String>, Vec<Said>) {
        let j =
            fleet_base::json::parse(&format!(r#"{{"tags":"{tags}","title":"{title}"}}"#)).unwrap();
        watch_gate(&j, pr, p, &no_file())
    }

    #[test]
    fn the_watch_gate_resolves_its_own_watch_with_the_pr_and_refuses_while_it_trips() {
        let ok = fake(
            &["watch-companion-loop"],
            &[("resolve gw-errors --pr o/r#42", 0, "")],
        );
        assert_eq!(
            gate("red", WATCH, "o/r#42", &ok),
            (None, vec![Said::Out("watch: gw-errors OK".into())])
        );
        // A bare #N names no repo: a recheck, no watermark.
        let bare = fake(&["watch-companion-loop"], &[("recheck gw-errors", 0, "")]);
        gate("red", WATCH, "42", &bare);
        assert!(bare
            .calls
            .borrow()
            .iter()
            .any(|c| c == "watch-companion-loop recheck gw-errors"));
        let trips = fake(&["watch-companion-loop"], &[("resolve", 1, "TRIP: 5xx 12")]);
        let (why, _) = gate("red", WATCH, "o/r#42", &trips);
        assert_eq!(
            why.as_deref(),
            Some("watch gw-errors did not read OK on resolve (exit 1): TRIP: 5xx 12")
        );
        // An errored item lands once resolve's recheck reads the probe again, a TRIP included; an ERROR refuses.
        let errored = "check(watch): gw-errors errored since 2026-12-31";
        let resolved = "watch-companion-loop: o/r#42 recorded\ngw-errors                    TRIP";
        let reads = fake(&["watch-companion-loop"], &[("resolve", 1, resolved)]);
        let (why, said) = gate("red", errored, "o/r#42", &reads);
        assert_eq!(why, None, "{said:?}");
        assert!(
            matches!(&said[..], [Said::Out(o)] if o.contains("reads again (TRIP on resolve)")),
            "{said:?}"
        );
        let still = fake(
            &["watch-companion-loop"],
            &[("resolve", 1, "gw-errors   ERROR")],
        );
        assert!(gate("red", errored, "o/r#42", &still).0.is_some());
        // NEGATIVE CONTROL: an item that is no red watch item probes nothing.
        let none = fake(&["watch-companion-loop"], &[]);
        assert_eq!(gate("fix", WATCH, "o/r#42", &none), (None, vec![]));
        assert!(none.calls.borrow().is_empty());
    }

    #[test]
    fn a_routed_watch_lands_and_its_pr_still_sets_the_watermark() {
        let p = fake(
            &["watch-companion-loop"],
            &[
                ("--route", 0, "watch gw-errors\towned:ar-1"),
                ("resolve", 1, "TRIP"),
            ],
        );
        let (why, said) = gate("red", WATCH, "o/r#42", &p);
        assert_eq!(why, None);
        assert_eq!(
            said,
            [
                Said::Err("agent-land: the fix watermark for gw-errors: watch gw-errors did not read OK on resolve (exit 1): TRIP".into()),
                Said::Out("watch gw-errors routes to owned:ar-1, so its close is not probed".into()),
            ]
        );
    }

    #[test]
    fn taken_causes_and_adopt_watches_are_probed_and_never_refuse() {
        let p = fake(
            &["watch-companion-loop", "fleet-triage"],
            &[
                ("--causes", 0, "red alert cause:d7\tcheck(alert): x firing\nred watch cause:95\tcheck(watch): free-routes tripped"),
                ("resolve free-routes --pr o/r#42", 1, "TRIP: down"),
            ],
        );
        let (why, said) = gate(
            "red alert cause:d7 cause:95",
            "check(alert): x firing",
            "o/r#42",
            &p,
        );
        assert_eq!(why, None);
        assert_eq!(
            said,
            [Said::Err("agent-land: watch free-routes did not read OK on resolve (exit 1): TRIP: down (a red this item took over, left to triage)".into())]
        );
        let adopt = fake(&["watch-companion-loop"], &[("recheck", 0, "")]);
        let (_, said) = gate(
            "adopt",
            "chore(review): land or close stranded PR o/r#42",
            "o/r#42",
            &adopt,
        );
        assert_eq!(
            said,
            [
                Said::Out("watch: pr-stranded OK (this adopted PR's watch)".into()),
                Said::Out("watch: pr-blocked OK (this adopted PR's watch)".into()),
            ]
        );
    }

    #[test]
    fn the_red_causes_file_is_written_once_and_empty_when_unread() {
        let s = fleet_base::test_util::Scratch::new("redclose-file");
        let f = s.0.join("red-causes");
        let p = fake(&["fleet-triage"], &[("--causes", 0, "red cause:a\tk")]);
        assert!(red_causes_file(&p, &no_file(), &f).unwrap());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "red cause:a\tk\n");
        let unread = fake(&[], &[]);
        assert!(!red_causes_file(&unread, &no_file(), &f).unwrap());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "");
    }

    /// A Sentinel state dir holding `w`'s state and, when given, its lastrun.
    fn state_dir(tag: &str, state: &str, lastrun: Option<&str>) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("redclose-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("qa.state"), format!("{state}\n")).unwrap();
        if let Some(at) = lastrun {
            std::fs::write(d.join("qa.lastrun"), format!("{at}\n")).unwrap();
        }
        d
    }

    #[test]
    fn a_tripped_or_erroring_watch_holds_the_close_unless_routed_or_quarantined() {
        let none = fake(&[], &[]);
        let trip = state_dir("trip", "TRIP", None);
        assert!(watch_close_held(&none, &trip, "qa", false, ""));
        let error = state_dir("error", "ERROR", None);
        assert!(watch_close_held(&none, &error, "qa", false, ""));
        let ok = state_dir("ok", "OK", None);
        let quiet = fake(&[], &[]);
        assert!(!watch_close_held(&quiet, &ok, "qa", false, ""));
        assert!(quiet.calls.borrow().is_empty(), "an OK state costs no call");
        assert!(!watch_close_held(&none, &trip, "other", false, ""));
        let routed = fake(&[], &[("--route", 0, "watch qa\talert")]);
        assert!(!watch_close_held(&routed, &trip, "qa", false, ""));
        let unrouted = fake(&[], &[("--route", 0, "watch qa\tqueue")]);
        assert!(watch_close_held(&unrouted, &trip, "qa", false, ""));
        let held = fake(&[], &[("quarantined", 0, "qa\t2026-12-30\tagent-3\twhy")]);
        assert!(!watch_close_held(&held, &trip, "qa", false, ""));
        let ownerless = fake(&[], &[("quarantined", 0, "qa\t2026-12-30\t-\twhy")]);
        assert!(watch_close_held(&ownerless, &trip, "qa", false, ""));
        // A quarantine list the loop could not read holds nothing back: the close stays held.
        let unread = fake(&[], &[("quarantined", 1, "qa\t2026-12-30\tagent-3\twhy")]);
        assert!(watch_close_held(&unread, &trip, "qa", false, ""));
        for d in [trip, error, ok] {
            std::fs::remove_dir_all(d).unwrap();
        }
    }

    #[test]
    fn an_errored_item_is_held_by_an_error_only() {
        let none = fake(&[], &[]);
        let trip = state_dir("errored-trip", "TRIP", None);
        assert!(!watch_close_held(&none, &trip, "qa", true, ""));
        let error = state_dir("errored-error", "ERROR", None);
        assert!(watch_close_held(&none, &error, "qa", true, ""));
        for d in [trip, error] {
            std::fs::remove_dir_all(d).unwrap();
        }
    }

    #[test]
    fn with_an_epoch_only_a_reading_at_or_after_it_holds() {
        let none = fake(&[], &[]);
        let d = state_dir("epoch", "TRIP", Some("200"));
        assert!(watch_close_held(&none, &d, "qa", false, "200"));
        assert!(watch_close_held(&none, &d, "qa", false, "150"));
        assert!(!watch_close_held(&none, &d, "qa", false, "201"));
        assert!(!watch_close_held(&none, &d, "qa", false, "x1"));
        let unread = state_dir("unread", "TRIP", None);
        assert!(!watch_close_held(&none, &unread, "qa", false, "1"));
        for d in [d, unread] {
            std::fs::remove_dir_all(d).unwrap();
        }
    }
}
