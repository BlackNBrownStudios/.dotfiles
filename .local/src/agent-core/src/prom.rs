//! The one Prometheus and VictoriaMetrics reader: the endpoints, the curl call and the success check
//! every fleet reader shares. `agent-core prom <verb>` is its CLI, which `.local/lib/prom.sh`'s
//! functions wrap for the waybar chips and the bash fleet tools; hub-core, the shepherd and claude-acct
//! call it in process. They all draw the cc:* recording rules and runner-exporter series, so one reader
//! keeps them from disagreeing about how a query is made or a wait is written.
//!
//! Endpoints stay out of the public repo: each is its environment variable, else its `KEY=value` line
//! in `~/.config/command-center/env` (stowed from the private overlay; the file agent-web's unit loads
//! as its EnvironmentFile): `CC_PROM_URL` for Prometheus, `CC_VM_URL` for VictoriaMetrics.

use std::process::Command;

use serde_json::Value;

/// Seconds one query may take when its caller names no default of its own, as the board's
/// `curl -m 10`; `PROM_TIMEOUT` overrides either ([`timeout`]).
pub const TIMEOUT_SECS: &str = "10"; // mechanism: a guard on a dead endpoint, unchanged from prom.sh

/// The machine GitHub's own runners are in the CI tables, and their pool in the wait queries: a place a
/// job runs, never a kind. The exporter files a job there under the kind it would have on ours, with
/// `hosted="true"`.
pub const HOSTED: &str = "github-hosted";

/// Scrape-target labels, stripped so two exporter pods during a rollout read as one row.
pub const W: &str = "max without (instance, pod, job, namespace, service, endpoint, container)";

/// A setting: the environment wins, else its `KEY=value` line in `~/.config/command-center/env`,
/// so a reader started from tmux, waybar or a unit needs no wrapper. None when neither sets it.
pub fn config(key: &str) -> Option<String> {
    if let Ok(v) = std::env::var(key) {
        return Some(v).filter(|v| !v.is_empty());
    }
    let home = std::env::var("HOME").ok()?;
    let file = std::fs::read_to_string(format!("{home}/.config/command-center/env")).ok()?;
    env_line(&file, key)
}

/// The value of `key` in a shell env file: the last `KEY=value` (or `export KEY=value`) line,
/// with one level of quotes removed. Anything fancier than that is not read.
fn env_line(file: &str, key: &str) -> Option<String> {
    file.lines()
        .filter_map(|l| {
            let l = l.trim();
            let l = l.strip_prefix("export ").unwrap_or(l);
            let v = l.strip_prefix(key)?.strip_prefix('=')?;
            Some(crate::conf::unquote(v).to_string())
        })
        .next_back()
        .filter(|v| !v.is_empty())
}

/// Why a query has no answer.
#[derive(Debug, PartialEq)]
pub enum Unread {
    /// The endpoint's variable is set nowhere.
    NoEndpoint,
    /// It did not answer, or answered something other than success.
    Failed,
}

/// Seconds a query may take: `PROM_TIMEOUT`, else the caller's `default`, so a bar module whose tick
/// is shorter cannot be stalled by a dead endpoint.
fn timeout(default: &str) -> String {
    std::env::var("PROM_TIMEOUT")
        .ok()
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| default.into())
}

/// `curl -sf -m <timeout> -G <url> --data-urlencode k=v ...`.
fn curl(url: &str, params: &[(&str, &str)], timeout: &str) -> Command {
    let mut cmd = Command::new("curl");
    cmd.args(["-sf", "-m", timeout, "-G", url]);
    for (k, v) in params {
        cmd.arg("--data-urlencode").arg(format!("{k}={v}"));
    }
    cmd
}

/// The body curl reads in `default` seconds unless `PROM_TIMEOUT` says, Err with why when it failed
/// (`did not answer (curl exit status: N)`, for the caller to put its endpoint before) or could not
/// start. Prometheus and Alertmanager share it.
pub fn curl_get(url: &str, params: &[(&str, &str)], default: &str) -> Result<String, String> {
    curl_for(url, params, &timeout(default))
}

/// `curl_get` in exactly `secs` seconds.
fn curl_for(url: &str, params: &[(&str, &str)], secs: &str) -> Result<String, String> {
    let out = curl(url, params, secs)
        .output()
        .map_err(|e| format!("curl: {e}"))?;
    if !out.status.success() {
        return Err(format!("did not answer (curl {})", out.status));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// `<base>/api/v1/<api>` with `params`: the raw answer, trailing newlines cut, when it says
/// `"status": "success"`; NoEndpoint for an empty base, Failed when it did not answer or said
/// anything else.
pub fn api(base: &str, api: &str, params: &[(&str, &str)]) -> Result<String, Unread> {
    api_within(base, api, params, &timeout(TIMEOUT_SECS))
}

/// `api`, in `secs` seconds.
fn api_within(
    base: &str,
    api: &str,
    params: &[(&str, &str)],
    secs: &str,
) -> Result<String, Unread> {
    if base.is_empty() {
        return Err(Unread::NoEndpoint);
    }
    let url = format!("{base}/api/v1/{api}");
    let body = curl_for(&url, params, secs).map_err(|_| Unread::Failed)?;
    let ok = serde_json::from_str::<Value>(&body).is_ok_and(|v| v["status"] == "success");
    if !ok {
        return Err(Unread::Failed);
    }
    Ok(body.trim_end_matches('\n').to_string())
}

/// `api_within` on `key`'s endpoint; NoEndpoint when no setting names it.
fn read(key: &str, path: &str, params: &[(&str, &str)], secs: &str) -> Result<String, Unread> {
    let base = config(key).ok_or(Unread::NoEndpoint)?;
    api_within(&base, path, params, secs)
}

/// An instant query of `key`'s endpoint, at `at` (epoch seconds) when given, in `secs` seconds.
fn instant(key: &str, query: &str, at: Option<&str>, secs: &str) -> Result<String, Unread> {
    match at.filter(|t| !t.is_empty()) {
        Some(t) => read(key, "query", &[("query", query), ("time", t)], secs),
        None => read(key, "query", &[("query", query)], secs),
    }
}

/// An instant query's JSON from Prometheus (`CC_PROM_URL`).
pub fn q(query: &str, at: Option<&str>) -> Result<String, Unread> {
    q_within(query, at, TIMEOUT_SECS)
}

/// `q` for a caller with its own bound: `default` seconds, unless `PROM_TIMEOUT` says.
pub fn q_within(query: &str, at: Option<&str>, default: &str) -> Result<String, Unread> {
    instant("CC_PROM_URL", query, at, &timeout(default))
}

/// `q` in exactly `secs` seconds, whatever `PROM_TIMEOUT` says: for a read whose guard is measured.
pub fn q_for(query: &str, at: Option<&str>, secs: &str) -> Result<String, Unread> {
    instant("CC_PROM_URL", query, at, secs)
}

/// An instant query's JSON from VictoriaMetrics (`CC_VM_URL`, its tailnet read endpoint, so any fleet
/// host reads it with no kube context). Prometheus keeps about 52 h (its retentionSize evicts first),
/// so a read over days goes here: VictoriaMetrics holds every remote-written series for 2 years.
pub fn vm(query: &str, at: Option<&str>) -> Result<String, Unread> {
    instant("CC_VM_URL", query, at, &timeout(TIMEOUT_SECS))
}

/// `vm` in exactly `secs` seconds, whatever `PROM_TIMEOUT` says: for a read whose guard is measured.
pub fn vm_for(query: &str, at: Option<&str>, secs: &str) -> Result<String, Unread> {
    instant("CC_VM_URL", query, at, secs)
}

/// A range query's JSON from Prometheus: `start` and `end` epochs, `step` in seconds.
pub fn range(query: &str, start: &str, end: &str, step: &str) -> Result<String, Unread> {
    let params = [
        ("query", query),
        ("start", start),
        ("end", end),
        ("step", step),
    ];
    read(
        "CC_PROM_URL",
        "query_range",
        &params,
        &timeout(TIMEOUT_SECS),
    )
}

/// A JSON array (or object, by its values) of label values as one PromQL `=~` alternation, each value
/// cut to `[A-Za-z0-9_-]` so config text cannot break out of the matcher, the empty ones dropped.
/// Blank text is no values; None for text that is not JSON or not a list.
pub fn label_re(json: &str) -> Option<String> {
    if json.trim().is_empty() {
        return Some(String::new());
    }
    let v: Value = serde_json::from_str(json).ok()?;
    let items: Vec<&Value> = match &v {
        Value::Array(a) => a.iter().collect(),
        Value::Object(o) => o.values().collect(),
        _ => return None,
    };
    let parts: Vec<String> = items
        .into_iter()
        .map(|x| {
            let s = match x {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            s.chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
                .collect::<String>()
        })
        .filter(|s| !s.is_empty())
        .collect();
    Some(parts.join("|"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_setting_from_an_env_file() {
        let f = "# endpoints\nCC_PROM_URL=http://old\nexport CC_PROM_URL=\"http://prom.lan\"\nCC_GRAFANA_URL='http://g'\nCC_HOSTS=\n";
        assert_eq!(
            env_line(f, "CC_PROM_URL").as_deref(),
            Some("http://prom.lan")
        );
        assert_eq!(env_line(f, "CC_GRAFANA_URL").as_deref(), Some("http://g"));
        assert_eq!(env_line(f, "CC_HOSTS"), None, "an empty value is no value");
        assert_eq!(
            env_line(f, "CC_PROM"),
            None,
            "a prefix of a key is not the key"
        );
    }

    #[test]
    fn label_values_become_one_safe_alternation() {
        assert_eq!(
            label_re(r#"["unity","ci-pool",7,"a\"|b)",""]"#).as_deref(),
            Some("unity|ci-pool|7|ab")
        );
        assert_eq!(label_re("[]").as_deref(), Some(""));
        assert_eq!(label_re("").as_deref(), Some(""), "no input is no values");
        assert_eq!(label_re(r#"{"a":"x","b":"y"}"#).as_deref(), Some("x|y"));
        // Negative controls: not JSON, and JSON that is not a list.
        assert_eq!(label_re("[unity"), None);
        assert_eq!(label_re(r#""unity""#), None);
    }

    #[test]
    fn curl_runs_with_the_timeout_it_was_given() {
        let args = |timeout| -> Vec<String> {
            curl("http://p/api/v1/query", &[("query", "up")], timeout)
                .get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect()
        };
        let want = "-sf -m 5 -G http://p/api/v1/query --data-urlencode query=up";
        assert_eq!(args("5").join(" "), want);
        assert_eq!(args("20").join(" "), want.replace("-m 5", "-m 20"));
    }

    #[test]
    fn no_endpoint_is_said_before_any_call() {
        // An empty base never reaches curl.
        assert_eq!(api("", "query", &[]), Err(Unread::NoEndpoint));
    }
}
