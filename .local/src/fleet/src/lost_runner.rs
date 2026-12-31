//! `ci-lost-runner <owner/repo> <job id>[,<job id>...]`: of a PR's red Actions jobs, the ones GitHub
//! cut because it lost their runner, each with the machine that ran it and when that machine last
//! booted. One line a lost job and nothing for a red that lost none, so a caller (agent-land on a red
//! check, fix-ci step 2) appends the output as it is.
//!
//! A job lost its runner when one of its failure annotations matches `LOST_RUNNER_RE` ("The
//! self-hosted runner: X lost communication with the server", "The runner has received a shutdown
//! signal"). The machine is the node `kube_pod_info` names for the runner's pod (an ARC runner's name
//! is its pod's), else the host `github_runner_state` gives the runner; its boot is
//! `node_boot_time_seconds`, by host or by node name. The first boot since the job started, when it
//! came before the job ended, is the reboot that cut it; so is a later boot whose machine was last
//! seen up (its old boot's last scrape) before the job ended, since GitHub ends a lost job minutes
//! after the runner goes quiet (ms-a2, 2026-12-30: down 20:14, job ended 20:23, booted 20:24 UTC, a
//! house power cut; ar-12615). A last boot before the start says the machine stayed up and the
//! runner went. `LOST_RUNNER_RE` is a POSIX ERE (no `\d`, `\s` or `(?i)`). `<owner/repo>` may be gh's `{owner}/{repo}`; a job id of `-`
//! (a check that is no job) is skipped.
//! Why: deskslim-1 rebooted at 09:04 on 2026-12-02 and cut every job on it; the reds read "lost
//! communication" and nothing named the machine or the reboot (ar-7471).

use agent_core::fmt::dur_secs;
use agent_core::prom;
use fleet_base::clock;
use fleet_base::ere::Ere;
use fleet_base::json::{self, Value};
use std::process::Command;

const DEFAULT_RE: &str = "lost communication with the server|runner has received a shutdown signal";
const OWN_EXIT: &str = "^Process completed with exit code [0-9]+[.]?$";

/// A machine's boot by host (`cc:host_instance`) and by node name (`node_uname_info`), so a k8s node
/// and a runner's host both match.
const BOOT_SERIES: &str = "node_boot_time_seconds * on (instance) group_left (host) cc:host_instance * on (instance) group_left (nodename) node_uname_info";

/// `gh api <path>` and its stdout; None when gh fails.
fn gh_api(path: &str, extra: &[&str]) -> Option<String> {
    gh_api_in(None, path, extra)
}

/// [`gh_api`] run in DIR, where gh's `{owner}/{repo}` names the checkout's repo.
fn gh_api_in(dir: Option<&std::path::Path>, path: &str, extra: &[&str]) -> Option<String> {
    let mut cmd = Command::new("gh");
    if let Some(d) = dir {
        cmd.current_dir(d);
    }
    cmd.arg("api").arg(path).args(extra);
    let out = fleet_base::output(&mut cmd).ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The top-level JSON values of `text` in order: `gh api --paginate` prints one array a page.
fn json_values(text: &str) -> Vec<&str> {
    let (mut out, mut depth, mut start) = (Vec::new(), 0usize, None);
    let (mut in_str, mut esc) = (false, false);
    for (i, c) in text.char_indices() {
        if in_str {
            match (esc, c) {
                (true, _) => esc = false,
                (false, '\\') => esc = true,
                (false, '"') => in_str = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' => in_str = true,
            '[' | '{' => {
                if depth == 0 {
                    start = Some(i);
                }
                depth += 1;
            }
            ']' | '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    if let Some(s) = start.take() {
                        out.push(&text[s..=i]);
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// The job's failure annotation messages, less the runner's own "Process completed with exit code"
/// line; None when gh cannot read them. Every page: a job's notices can push its failures past the
/// first. REPO may be gh's `{owner}/{repo}` with DIR the checkout (pr_ci_jobs reads it there too).
pub(crate) fn failures(repo: &str, id: &str, dir: Option<&std::path::Path>) -> Option<Vec<String>> {
    let text = gh_api_in(
        dir,
        &format!("repos/{repo}/check-runs/{id}/annotations?per_page=100"),
        &["--paginate"],
    )?;
    let own = Ere::new(OWN_EXIT);
    let mut msgs = Vec::new();
    for page in json_values(&text) {
        for a in json::parse(page)?.items() {
            if a.str_at("annotation_level") == "failure" && !own.is_match(a.str_at("message")) {
                msgs.push(a.str_at("message").to_string());
            }
        }
    }
    Some(msgs)
}

/// The first series' value of `label` in a Prometheus answer, empty for none.
fn series_label(answer: &str, label: &str) -> String {
    json::parse(answer)
        .map(|v| {
            v.at("data")
                .at("result")
                .items()
                .first()
                .map(|s| s.at("metric").str_at(label).to_string())
                .unwrap_or_default()
        })
        .unwrap_or_default()
}

/// The node or host that ran `runner`, empty when no series names one; None when Prometheus did not
/// answer. `\` and `"` are escaped so the name stays one PromQL string.
fn machine(runner: &str) -> Option<String> {
    let r = runner.replace('\\', "\\\\").replace('"', "\\\"");
    let by = |q: String, label: &str| prom::q(&q, None).ok().map(|a| series_label(&a, label));
    let node = by(
        format!("max by (node) (last_over_time(kube_pod_info{{pod=\"{r}\"}}[2d]))"),
        "node",
    )?;
    if !node.is_empty() {
        return Some(node);
    }
    by(
        format!("max by (host) (last_over_time(github_runner_state{{name=\"{r}\"}}[2d]))"),
        "host",
    )
}

/// `machine`'s epoch in an answer of epochs (a boot, a last scrape): the latest of its
/// series, None for none.
fn epoch_of(answer: &str, machine: &str) -> Option<i64> {
    let v = json::parse(answer)?;
    v.at("data")
        .at("result")
        .items()
        .iter()
        .filter(|s| {
            s.at("metric").str_at("host") == machine || s.at("metric").str_at("nodename") == machine
        })
        .filter_map(|s| match s.at("value").items().get(1)? {
            Value::Str(t) => t.parse::<f64>().ok(),
            n => n.as_f64(),
        })
        .map(|t| t.floor() as i64)
        .max()
}

/// `Dec 2 09:04 (1h12m ago)`, the zone the machine's own.
fn boot_at(epoch: i64, now: i64) -> String {
    let local = clock::local_minute(epoch);
    let month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let m: usize = local[5..7].parse().unwrap_or(1);
    let day: u32 = local[8..10].parse().unwrap_or(0);
    format!(
        "{} {} {} ({} ago)",
        month[m.clamp(1, 12) - 1],
        day,
        &local[11..16],
        dur_secs((now - epoch) as f64)
    )
}

/// The job's name, runner, start and end, None when GitHub did not give the job.
fn read_job(repo: &str, id: &str) -> Option<[String; 4]> {
    let job = gh_api(
        &format!("repos/{repo}/actions/jobs/{id}"),
        &[
            "--jq",
            r#"[.name, (.runner_name // ""), (.started_at // ""), (.completed_at // "")] | join("\u001f")"#,
        ],
    )?;
    let job = job.trim_end_matches('\n');
    if job.is_empty() {
        return None;
    }
    let mut f = job.split('\u{1f}');
    let mut next = || f.next().unwrap_or("").to_string();
    Some([next(), next(), next(), next()])
}

/// The verdict once the runner's machine and its last boot are known.
fn verdict(head: &str, m: &str, boot: i64, [started, ended]: [&str; 2], now: i64) -> String {
    let start = clock::iso_epoch(started).filter(|_| !started.is_empty());
    let end = clock::iso_epoch(ended).filter(|_| !ended.is_empty());
    let Some(start) = start else {
        return format!("{head} on {m}, which booted at {}", boot_at(boot, now));
    };
    if boot < start {
        return format!(
            "{head} on {m}, up since {}: the machine stayed up and the runner went",
            boot_at(boot, now)
        );
    }
    // The last boot is at or after the start, but a later reboot can hide the one that cut the job:
    // the verdict is the first boot since the start.
    let q = format!(
        "min by (host, nodename) (min_over_time(({BOOT_SERIES} >= {start})[{}s:1m]))",
        now - start + 60
    );
    let first = prom::q(&q, None).ok().and_then(|a| epoch_of(&a, m));
    match (first, end) {
        (None, _) => format!(
            "{head} on {m}, last booted at {}; its first boot since the job started was not read",
            boot_at(boot, now)
        ),
        // GitHub ends a lost job minutes after its runner goes quiet, so a boot after the end can
        // still be the reboot that cut it: what decides is when the machine went down, the last
        // scrape of its old boot. `timestamp` takes the bare selector, since on an expression it
        // gives the step time, which a lookback tail pushes past the real scrape.
        (Some(first), Some(end)) if first > end => {
            let q = format!(
                "max by (host, nodename) (max_over_time((timestamp(node_boot_time_seconds) and node_boot_time_seconds < {first})[{}s:1m]) * on (instance) group_left (host) cc:host_instance * on (instance) group_left (nodename) node_uname_info)",
                now - start + 60
            );
            let down = prom::q(&q, None).ok().and_then(|a| epoch_of(&a, m));
            down_verdict(head, m, first, down, end, now)
        }
        (Some(first), _) => format!(
            "{head} on {m}, which rebooted at {} while the job ran",
            boot_at(first, now)
        ),
    }
}

/// The verdict on a machine that first booted after the job ended, from `down`, the last scrape
/// of its old boot: down before the end, the outage cut the job.
fn down_verdict(head: &str, m: &str, first: i64, down: Option<i64>, end: i64, now: i64) -> String {
    match down {
        Some(d) if d < end => format!(
            "{head} on {m}, which went down at {} while the job ran and booted again at {}: that outage cut it",
            boot_at(d, now),
            boot_at(first, now)
        ),
        Some(_) => format!(
            "{head} on {m}, which went down after the job ended and booted at {}: no boot cut it",
            boot_at(first, now)
        ),
        None => format!(
            "{head} on {m}, which first booted after the job ended, at {}; when it went down was not read",
            boot_at(first, now)
        ),
    }
}

/// The line for one job id, None when it lost no runner. `last` holds every machine's last boot,
/// read once.
fn line(repo: &str, id: &str, re: &Ere, now: i64, last: &mut Option<String>) -> Option<String> {
    if !failures(repo, id, None)?.iter().any(|m| re.is_match(m)) {
        return None;
    }
    let Some([name, runner, started, ended]) = read_job(repo, id) else {
        return Some(format!(
            "job {id}: lost its runner; the job could not be read, so its runner is not known"
        ));
    };
    let name = if name.is_empty() {
        format!("job {id}")
    } else {
        name
    };
    if runner.is_empty() {
        return Some(format!(
            "{name}: lost its runner, which GitHub did not name"
        ));
    }
    let head = format!("{name}: lost its runner {runner}");
    let Some(m) = machine(&runner) else {
        return Some(format!(
            "{head}; Prometheus did not answer, so its machine was not read"
        ));
    };
    if m.is_empty() {
        return Some(format!(
            "{head}; its machine is not known (no kube_pod_info or github_runner_state names it)"
        ));
    }
    let last = last.get_or_insert_with(|| {
        let q = format!("max by (host, nodename) ({BOOT_SERIES})");
        prom::q(&q, None).unwrap_or_default()
    });
    let Some(boot) = epoch_of(last, &m) else {
        return Some(format!("{head} on {m}, whose boot time was not read"));
    };
    Some(verdict(&head, &m, boot, [&started, &ended], now))
}

pub fn main(args: &[String]) -> i32 {
    let [repo, ids] = args else {
        eprintln!("usage: ci-lost-runner <owner/repo> <job id>[,<job id>...]");
        return 2;
    };
    let re = Ere::new(&std::env::var("LOST_RUNNER_RE").unwrap_or_else(|_| DEFAULT_RE.to_string()));
    let now = clock::now_f64() as i64;
    let mut last = None;
    for id in ids.split(',').flat_map(|s| s.split_whitespace()) {
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        if let Some(l) = line(repo, id, &re, now, &mut last) {
            println!("{l}");
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_split_into_their_arrays_and_strings_hide_brackets() {
        assert_eq!(
            json_values(r#"[{"m":"a ] \" ["}][] [{"m":"b"}]"#),
            [r#"[{"m":"a ] \" ["}]"#, "[]", r#"[{"m":"b"}]"#]
        );
    }

    #[test]
    fn a_boot_is_the_latest_series_of_the_machine_by_host_or_node_name() {
        let a = r#"{"data":{"result":[
          {"metric":{"host":"h1","nodename":"n1"},"value":[0,"100.9"]},
          {"metric":{"host":"h1","nodename":"n2"},"value":[0,"300"]},
          {"metric":{"host":"h2","nodename":"n3"},"value":[0,"500"]}]}}"#;
        assert_eq!(epoch_of(a, "h1"), Some(300));
        assert_eq!(epoch_of(a, "n1"), Some(100));
        assert_eq!(epoch_of(a, "ghost"), None);
    }

    #[test]
    fn a_boot_after_the_end_cut_the_job_when_the_machine_went_down_before_the_end() {
        let (first, end, now) = (1_000_600, 1_000_540, 1_010_000);
        let cut = down_verdict("j", "ms-a2", first, Some(1_000_000), end, now);
        assert!(
            cut.contains("while the job ran") && cut.ends_with("that outage cut it"),
            "{cut}"
        );
        let up = down_verdict("j", "ms-a2", first, Some(1_000_560), end, now);
        assert!(up.ends_with("no boot cut it"), "{up}");
        let unread = down_verdict("j", "ms-a2", first, None, end, now);
        assert!(
            unread.ends_with("was not read") && !unread.contains("no boot"),
            "{unread}"
        );
    }

    #[test]
    fn a_series_label_is_the_first_series_or_empty() {
        let a = r#"{"data":{"result":[{"metric":{"node":"n"},"value":[0,"1"]}]}}"#;
        assert_eq!(series_label(a, "node"), "n");
        assert_eq!(series_label(r#"{"data":{"result":[]}}"#, "node"), "");
    }

    #[test]
    fn a_boot_reads_as_its_local_time_and_age() {
        // 2026-12-02 09:04:00 UTC is 1796202240; the local zone shifts the clock, not the age.
        let s = boot_at(1_796_202_240, 1_796_202_240 + 4320);
        assert!(s.ends_with("(1h12m ago)"), "{s}");
    }
}
