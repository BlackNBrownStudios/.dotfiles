//! alertmanager-fleet - the probe behind the alertmanager-fleet Sentinel watch.
//!
//!   alertmanager-fleet --url URL        URL: the Alertmanager base, from the watch manifest
//!
//! Exit 0 when no fleet=fix alert is active (unsilenced, uninhibited, severity not none); exit 1
//! with one line per firing alert and its subject, then `since:`, `systems:`, `page:` and the
//! `fleet=fix firing:` summary (the watch manifest's description says what each line feeds). Exit 2
//! with an `unreadable:` line when Alertmanager does not answer with an alert list, or when the
//! Watchdog alert is not active: Watchdog always fires while Prometheus evaluates rules, so without
//! it zero fleet=fix alerts proves nothing, and the watch read OK while Prometheus was down (ar-9609).
//! watch-companion-loop reads an `unreadable:` line as UNKNOWN and holds the last state.
//! A CI job-wait alert (ForgejoJobQueuedTooLong, one per job) is named by its runner label set, not
//! its job_name: triage keys a cause on the line, so one full pool is one red, not one per waiting
//! job (9 items for one docker pool on 2026-12-22, ar-11295). Alerts on separate hosts stay separate.
//! A pod alert is named by the pod's workload and its node for the same reason (12 items for one
//! fault on 2026-12-31, ar-13352).
//! A silenced fleet=fix alert never trips the watch (no page, no red), but its name is written to
//! <state dir>/alertmanager-fleet.silenced, a file the loop keeps on OK (it deletes .out): `alerts_held`
//! (reds/settle.rs) reads it, so a silenced blind alert still holds the open check(alert) rows (ar-11354).
//!
//! It was the bash program `.local/bin/alertmanager-fleet`, and keeps its arguments, lines, exit
//! codes and queries; Alertmanager is read by running curl by name through PATH.

use fleet_base::ere::collate;
use fleet_base::json::{self, Value};
use std::process::{Command, Stdio};

const ME: &str = "alertmanager-fleet";
/// mechanism: the bash curl's `--max-time`, in seconds.
const MAX_TIME: &str = "15";
const WATCHDOG_Q: &str = "active=true&filter=alertname%3D%22Watchdog%22";
const SILENCED_Q: &str = "active=true&silenced=true&filter=fleet%3D%22fix%22";
const FLEET_Q: &str = "active=true&silenced=false&inhibited=false&filter=fleet%3D%22fix%22&filter=severity!%3D%22none%22";
/// The labels that name an alert's subject, first truthy one wins (the bash jq's `//` chain); the
/// node-exporter instance and the pod's workload stand between `requested_model` and `bot`, and
/// between `bot` and `service`, in [`subject`].
const SUBJECT_HEAD: &str =
    "host nodename labels job_name cronjob owner_name litellm_model_name requested_model";
const SUBJECT_TAIL: &str = "service instance app_id node source job workload";
/// The characters of a ReplicaSet hash and a pod suffix, as Kubernetes generates them.
const POD_CHARS: &[u8] = b"bcdfghjklmnpqrstvwxz2456789";

/// The check as `.local/bin/alertmanager-fleet` runs it: `args` after the name, the exit code.
pub fn cli(args: &[String]) -> i32 {
    let mut url = String::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--url" => match it.next() {
                Some(u) => url = u.trim_end_matches('/').to_string(),
                None => return usage("--url needs a value"),
            },
            other => return usage(&format!("unknown argument {other}")),
        }
    }
    if url.is_empty() {
        return usage("--url is required");
    }
    let am = Am {
        host: host_of(&url),
        url,
    };
    match run(&am) {
        Ok(rc) => rc,
        Err(line) => {
            crate::out_line(&line);
            2
        }
    }
}

fn usage(why: &str) -> i32 {
    eprintln!("{ME}: {why}");
    fleet_base::EX_USAGE
}

/// The Alertmanager base and its host, the name every `unreadable:` line gives.
struct Am {
    url: String,
    host: String,
}

impl Am {
    /// The alert list a query answers; Err is the `unreadable:` line. curl's own error goes to
    /// stderr, which the loop keeps in the watch's evidence.
    fn alerts(&self, query: &str) -> Result<Vec<Value>, String> {
        let out = fleet_base::output(
            Command::new("curl")
                .args(["-sSf", "--max-time", MAX_TIME])
                .arg(format!("{}/api/v2/alerts?{query}", self.url))
                .stderr(Stdio::inherit()),
        );
        let body = match out {
            Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).into_owned(),
            Ok(_) => return Err(format!("unreadable: {}", self.host)),
            Err(e) => {
                eprintln!("{ME}: curl: {e}");
                return Err(format!("unreadable: {}", self.host));
            }
        };
        match json::parse(&body) {
            Some(Value::Arr(a)) => Ok(a),
            _ => Err(format!(
                "unreadable: {} answered with no alert list",
                self.host
            )),
        }
    }
}

/// Every step after the arguments; Err is the `unreadable:` line of an exit 2.
fn run(am: &Am) -> Result<i32, String> {
    // Silenced and inhibited count here: a Watchdog that is active at all proves Prometheus sends.
    if am.alerts(WATCHDOG_Q)?.is_empty() {
        return Err(format!(
            "unreadable: no Watchdog alert on {}, so Prometheus is not evaluating rules",
            am.host
        ));
    }
    record_silenced(am);
    let alerts = am.alerts(FLEET_Q)?;
    let rows = alerts
        .iter()
        .map(row)
        .collect::<Result<Vec<_>, String>>()
        .map_err(|_| {
            format!(
                "unreadable: {} sent an alert list jq could not read",
                am.host
            )
        })?;
    let r = rows.join("\n");
    let lines = sorted_unique(
        r.lines()
            .map(|l| l.split('\t').next().unwrap_or(""))
            .filter(|l| !l.is_empty()),
    );
    if lines.is_empty() {
        return Ok(0);
    }
    let mut out = lines.clone();
    out.extend(since_lines(&r));
    if let Some(s) = systems(&alerts).filter(|s| !s.is_empty()) {
        out.push(format!("systems: {s}"));
    }
    out.push(format!("page: {}", page(&alerts)));
    out.push(format!(
        "fleet=fix firing: {}",
        lines.join(";").replace(';', "; ")
    ));
    crate::core_cli::print_lines(out);
    Ok(1)
}

/// `${url#*://}`, then `${host#*@}`, then `${host%%/*}`: the host, without scheme, userinfo or path.
fn host_of(url: &str) -> String {
    let h = url.split_once("://").map_or(url, |(_, r)| r);
    let h = h.split_once('@').map_or(h, |(_, r)| r);
    h.split('/').next().unwrap_or("").to_string()
}

/// Write the silenced fleet=fix alert names beside the watch state, or remove the record when there
/// is none; a missing state dir or a failed read leaves the last record as it was.
fn record_silenced(am: &Am) {
    let home = fleet_base::var("HOME");
    let sdir = std::path::PathBuf::from(fleet_base::var_or(
        "SENTINEL_STATE",
        &format!("{home}/.local/state/watch-companion"),
    ));
    if !sdir.is_dir() {
        return;
    }
    let Ok(sil) = am.alerts(SILENCED_Q) else {
        return;
    };
    let names = sorted_unique(silenced_names(&sil).iter().flat_map(|n| n.split('\n'))).join("\n");
    let names = names.trim_end_matches('\n');
    let file = sdir.join("alertmanager-fleet.silenced");
    if names.is_empty() {
        let _ = std::fs::remove_file(&file);
        return;
    }
    agent_core::files::report_write(
        &file,
        agent_core::files::replace(&file, format!("{names}\n")),
    );
}

/// jq's `.[] | select((.status.silencedBy // []) | length > 0) | .labels.alertname`, raw: the names
/// written before the first element jq could not read.
fn silenced_names(alerts: &[Value]) -> Vec<String> {
    let mut names = Vec::new();
    for a in alerts {
        let Ok(status) = json::index(a, "status") else {
            break;
        };
        let Ok(by) = json::index(status, "silencedBy") else {
            break;
        };
        let held = match by {
            Value::Arr(v) => !v.is_empty(),
            Value::Obj(kv) => !kv.is_empty(),
            Value::Str(s) => !s.is_empty(),
            Value::Null | Value::Bool(false) => false,
            Value::Bool(true) => break,
            n => n.f().abs() > 0.0,
        };
        if !held {
            continue;
        }
        match json::index(a, "labels").and_then(|l| json::index(l, "alertname")) {
            Ok(n) => names.push(n.text()),
            Err(_) => break,
        }
    }
    names
}

/// One alert's `<alertname> <subject>[ <node>][ <kind>]<TAB><startsAt epoch or empty>` line; Err where the
/// bash jq failed on it (an element or label set that is no object, a subject or kind that is no
/// string).
fn row(a: &Value) -> Result<String, String> {
    let labels = json::index(a, "labels")?;
    let name = json::index(labels, "alertname")?.text();
    let (subj, node) = subject(labels);
    let subj = match subj {
        Value::Str(s) => spaces_to(&s, "_"),
        v => return Err(not_string(&v)),
    };
    let node = node.map_or(String::new(), |n| format!(" {}", spaces_to(&n, "_")));
    let kind = match labels.at("kind") {
        Value::Str(k) => format!(" {k}"),
        k if !k.truthy() => String::new(),
        k => return Err(format!("string and {} cannot be added", k.kind())),
    };
    let start = match a.at("startsAt") {
        Value::Str(s) => fleet_base::clock::jq_epoch(s).map_or(String::new(), |t| t.to_string()),
        s if !s.truthy() => String::new(),
        s => return Err(not_string(s)),
    };
    Ok(format!("{name} {subj}{node}{kind}\t{start}"))
}

/// jq's error for a non-string `test`.
fn not_string(v: &Value) -> String {
    format!("{} cannot be matched, as it is not a string", v.kind())
}

/// The alert's subject: the first truthy label of the bash jq's `//` chain, `-` when none is; and
/// the pod's node when the pod is that subject and the alert has one.
fn subject(labels: &Value) -> (Value, Option<String>) {
    let first = |keys: &str| {
        keys.split(' ')
            .map(|k| labels.at(k))
            .find(|v| v.truthy())
            .cloned()
    };
    let node_exporter = (*labels.at("job") == Value::Str("node-exporter".into()))
        .then(|| labels.at("instance"))
        .filter(|v| v.truthy())
        .cloned();
    let bot = Some(labels.at("bot")).filter(|v| v.truthy()).cloned();
    if let Some(named) = first(SUBJECT_HEAD).or(node_exporter).or(bot) {
        return (named, None);
    }
    if let Value::Str(pod) = labels.at("pod") {
        let node = match labels.at("node") {
            Value::Str(n) if !n.is_empty() => Some(n.clone()),
            _ => None,
        };
        return (Value::Str(pod_workload(pod)), node);
    }
    let rest = first(SUBJECT_TAIL).unwrap_or_else(|| Value::Str("-".into()));
    (rest, None)
}

/// `sub("(-[bcdfghjklmnpqrstvwxz2456789]{5,10})?-[bcdfghjklmnpqrstvwxz2456789]{5}$"; "")`: a pod name
/// less its pod suffix, and its ReplicaSet hash or a generated Job's 5-character suffix (a KEDA
/// ScaledJob's pod) when it has one, so every pod of one workload is one subject and a replacement
/// pod is the same red (ar-13085, ar-13352).
fn pod_workload(pod: &str) -> String {
    let b = pod.as_bytes();
    let n = b.len();
    let ok = |c: &u8| POD_CHARS.contains(c);
    if n < 7 || !b[n - 5..].iter().all(ok) || b[n - 6] != b'-' {
        return pod.to_string();
    }
    let hash = b[..n - 6].iter().rev().take_while(|c| ok(c)).count();
    match (n - 6).checked_sub(hash + 1) {
        Some(d) if (5..=10).contains(&hash) && b[d] == b'-' => pod[..d].to_string(),
        _ => pod[..n - 6].to_string(),
    }
}

/// jq's `gsub("[[:space:]]+"; with)`: each run of white space as `with`.
fn spaces_to(s: &str, with: &str) -> String {
    fleet_base::ere::Ere::new("[[:space:]]+").replace(s, with, true)
}

/// `sort -u` of lines: the locale's order, each line once.
fn sorted_unique<'a>(lines: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut v: Vec<String> = lines.map(str::to_string).collect();
    v.sort_by(|a, b| collate(a, b));
    v.dedup();
    v
}

/// The awk over the rows: per subject line, its earliest whole-number start, as
/// `since: <epoch> <line>`, sorted.
fn since_lines(r: &str) -> Vec<String> {
    let mut m: Vec<(String, String)> = Vec::new();
    for line in r.split('\n') {
        let mut f = line.split('\t');
        let (k, v) = (f.next().unwrap_or(""), f.next().unwrap_or(""));
        if !agent_core::digits(v) {
            continue;
        }
        match m.iter_mut().find(|(key, _)| key == k) {
            Some(slot) if earlier(v, &slot.1) => slot.1 = v.to_string(),
            Some(_) => {}
            None => m.push((k.to_string(), v.to_string())),
        }
    }
    let mut out: Vec<String> = m
        .into_iter()
        .map(|(k, v)| format!("since: {v} {k}"))
        .collect();
    out.sort_by(|a, b| collate(a, b));
    out
}

/// awk's numeric `<` on two whole numbers of any length.
fn earlier(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim_start_matches('0'), b.trim_start_matches('0'));
    (a.len(), a) < (b.len(), b)
}

/// jq's `[.[].labels | select((.system // "") != "") | "\(.alertname)=\(.system | <trim> |
/// <collapse>)"] | unique | join(" ")`; None where jq failed (a system that is no string).
fn systems(alerts: &[Value]) -> Option<String> {
    let mut v = Vec::new();
    for a in alerts {
        let l = a.at("labels");
        let sys = match l.at("system") {
            Value::Str(s) if s.is_empty() => continue,
            Value::Str(s) => s,
            s if !s.truthy() => continue,
            _ => return None,
        };
        let sep = |c: char| c.is_whitespace() || c == ',';
        let clean: Vec<&str> = sys.split(sep).filter(|p| !p.is_empty()).collect();
        let clean = clean.join(",");
        v.push(format!("{}={clean}", l.at("alertname").text()));
    }
    v.sort();
    v.dedup();
    Some(v.join(" "))
}

/// The page level: the highest severity among the firing alerts (critical high, info low, any
/// other normal).
fn page(alerts: &[Value]) -> &'static str {
    let rank = |a: &Value| match a.at("labels").at("severity").as_str() {
        Some("critical") => 3,
        Some("info") => 1,
        _ => 2,
    };
    match alerts.iter().map(rank).max().unwrap_or(2) {
        3 => "high",
        1 => "low",
        _ => "normal",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alerts(s: &str) -> Vec<Value> {
        json::parse(s).unwrap().items().to_vec()
    }

    #[test]
    fn the_host_drops_scheme_userinfo_and_path() {
        assert_eq!(
            host_of("https://user:secret@am.example/prefix"),
            "am.example"
        );
        assert_eq!(host_of("am.example:9093"), "am.example:9093");
    }

    #[test]
    fn a_pod_is_named_by_its_workload_less_its_suffix_and_a_whole_hash() {
        for (pod, want) in [
            ("kube-state-metrics-7c9d8f6b5d-x2k4p", "kube-state-metrics"),
            // a DaemonSet's pod, then the one that replaced it (ar-13085)
            ("agent-x7k2p", "agent"),
            ("agent-m4qzd", "agent"),
            // a KEDA ScaledJob's pod: the Job's suffix, then the pod's (ar-13352)
            ("forgejo-runner-mx2mv-dx8l5", "forgejo-runner"),
            // NEGATIVE CONTROLS: a part too short or too long for a hash stays, and so do a
            // StatefulSet's number, a plain word and a bare suffix
            ("web-7c9d-x2k4p", "web-7c9d"),
            ("web-7c9d8f6b5d22-x2k4p", "web-7c9d8f6b5d22"),
            ("loki-0", "loki-0"),
            ("node-agent", "node-agent"),
            ("x2k4p", "x2k4p"),
        ] {
            assert_eq!(pod_workload(pod), want);
        }
    }

    #[test]
    fn the_subject_follows_the_label_chain_and_a_bad_element_fails_the_read() {
        let a = alerts(
            r#"[{"labels":{"alertname":"A","job":"node-exporter","instance":"razer laptop","kind":"disk"},"startsAt":"2026-12-13T05:00:00.5Z"},
                {"labels":{"alertname":"B","labels":"docker","job_name":"lint"}},
                {"labels":{"alertname":"C"}}]"#,
        );
        assert_eq!(row(&a[0]).unwrap(), "A razer_laptop disk\t1797138000");
        assert_eq!(row(&a[1]).unwrap(), "B docker\t");
        assert_eq!(row(&a[2]).unwrap(), "C -\t");
        let pods = alerts(
            r#"[{"labels":{"alertname":"P","pod":"agent-x7k2p","node":"n1","kind":"disk"}},
                {"labels":{"alertname":"P","pod":"agent-x7k2p","node":""}},
                {"labels":{"alertname":"P","pod":"agent-x7k2p","node":"n1","host":"h1"}}]"#,
        );
        assert_eq!(row(&pods[0]).unwrap(), "P agent n1 disk\t");
        assert_eq!(row(&pods[1]).unwrap(), "P agent\t");
        assert_eq!(row(&pods[2]).unwrap(), "P h1\t");
        assert!(row(&Value::Num(1.0)).is_err());
        assert!(row(&alerts(r#"[{"labels":{"alertname":"D","host":5}}]"#)[0]).is_err());
    }

    #[test]
    fn since_keeps_each_line_earliest_start_and_systems_trim_and_join() {
        let r = "A x\t20\nA x\t100\nB y\t\nC z\t5";
        assert_eq!(since_lines(r), vec!["since: 20 A x", "since: 5 C z"]);
        let a = alerts(
            r#"[{"labels":{"alertname":"N","system":" deploy , ci "}},{"labels":{"alertname":"M","system":""}},{"labels":{"alertname":"N","system":"deploy,ci"}}]"#,
        );
        assert_eq!(systems(&a).as_deref(), Some("N=deploy,ci"));
        assert_eq!(systems(&alerts(r#"[{"labels":{"system":1}}]"#)), None);
        assert_eq!(page(&a), "normal");
    }

    #[test]
    fn only_a_held_silence_names_its_alert() {
        let a = alerts(
            r#"[{"labels":{"alertname":"H"},"status":{"silencedBy":["s1"]}},{"labels":{"alertname":"O"},"status":{"silencedBy":[]}}]"#,
        );
        assert_eq!(silenced_names(&a), vec!["H"]);
    }
}
