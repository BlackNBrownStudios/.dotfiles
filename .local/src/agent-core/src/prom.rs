//! The one Prometheus and VictoriaMetrics reader: the endpoints, the curl call and the success check
//! every fleet reader shares. `agent-core prom <verb>` is its CLI, which `.local/lib/prom.sh`'s
//! functions wrap for the waybar chips and the bash fleet tools; hub-core and the shepherd call it in
//! process. They all draw the cc:* recording rules and runner-exporter series, so one reader keeps them
//! from disagreeing about how a query is made or a wait is written.
//!
//! Endpoints stay out of the public repo: each is its environment variable, else its `KEY=value` line
//! in `~/.config/command-center/env` (stowed from the private overlay; the file agent-web's unit loads
//! as its EnvironmentFile): `CC_PROM_URL` for Prometheus, `CC_VM_URL` for VictoriaMetrics.

use std::process::Command;

use serde_json::Value;

/// Seconds one query may take, as the board's `curl -m 10`; `PROM_TIMEOUT` overrides it, so a bar
/// module whose tick is shorter cannot be stalled by a dead endpoint.
pub const TIMEOUT_SECS: &str = "10"; // mechanism: a guard on a dead endpoint, unchanged from prom.sh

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

/// `curl -sf -m <PROM_TIMEOUT> -G <url> --data-urlencode k=v ...`: the body, Err with why when curl
/// failed (`did not answer (curl exit status: N)`, for the caller to put its endpoint before) or could
/// not start. Prometheus and Alertmanager share it.
pub fn curl_get(url: &str, params: &[(&str, &str)]) -> Result<String, String> {
    let timeout = std::env::var("PROM_TIMEOUT")
        .ok()
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| TIMEOUT_SECS.into());
    let mut cmd = Command::new("curl");
    cmd.args(["-sf", "-m", &timeout, "-G", url]);
    for (k, v) in params {
        cmd.arg("--data-urlencode").arg(format!("{k}={v}"));
    }
    let out = cmd.output().map_err(|e| format!("curl: {e}"))?;
    if !out.status.success() {
        return Err(format!("did not answer (curl {})", out.status));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// `<base>/api/v1/<api>` with `params`: the raw answer, trailing newlines cut, when it says
/// `"status": "success"`; NoEndpoint for an empty base, Failed when it did not answer or said
/// anything else.
pub fn api(base: &str, api: &str, params: &[(&str, &str)]) -> Result<String, Unread> {
    if base.is_empty() {
        return Err(Unread::NoEndpoint);
    }
    let body = curl_get(&format!("{base}/api/v1/{api}"), params).map_err(|_| Unread::Failed)?;
    let ok = serde_json::from_str::<Value>(&body).is_ok_and(|v| v["status"] == "success");
    if !ok {
        return Err(Unread::Failed);
    }
    Ok(body.trim_end_matches('\n').to_string())
}

/// `api` on `key`'s endpoint; NoEndpoint when no setting names it.
fn read(key: &str, path: &str, params: &[(&str, &str)]) -> Result<String, Unread> {
    api(&config(key).ok_or(Unread::NoEndpoint)?, path, params)
}

/// An instant query of `key`'s endpoint, at `at` (epoch seconds) when given.
fn instant(key: &str, query: &str, at: Option<&str>) -> Result<String, Unread> {
    match at.filter(|t| !t.is_empty()) {
        Some(t) => read(key, "query", &[("query", query), ("time", t)]),
        None => read(key, "query", &[("query", query)]),
    }
}

/// An instant query's JSON from Prometheus (`CC_PROM_URL`).
pub fn q(query: &str, at: Option<&str>) -> Result<String, Unread> {
    instant("CC_PROM_URL", query, at)
}

/// An instant query's JSON from VictoriaMetrics (`CC_VM_URL`, its tailnet read endpoint, so any fleet
/// host reads it with no kube context). Prometheus keeps about 52 h (its retentionSize evicts first),
/// so a read over days goes here: VictoriaMetrics holds every remote-written series for 2 years.
pub fn vm(query: &str, at: Option<&str>) -> Result<String, Unread> {
    instant("CC_VM_URL", query, at)
}

/// A range query's JSON from Prometheus: `start` and `end` epochs, `step` in seconds.
pub fn range(query: &str, start: &str, end: &str, step: &str) -> Result<String, Unread> {
    let params = [
        ("query", query),
        ("start", start),
        ("end", end),
        ("step", step),
    ];
    read("CC_PROM_URL", "query_range", &params)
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

/// Seconds as text (`prom_dur`'s argument) as [`crate::fmt::dur_secs`] reads them: the whole part
/// before any `.`, and `-` for anything that is not a number.
pub fn dur(text: &str) -> String {
    let whole = text.split('.').next().unwrap_or("");
    crate::whole(whole).map_or_else(|| "-".into(), |s| crate::fmt::dur_secs(s as f64))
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
    fn a_duration_reads_as_prom_dur_did() {
        for (s, want) in [
            ("45", "45s"),
            ("2160", "36m"),
            ("8880.9", "2h28m"),
            ("273600", "3d4h"),
            ("0", "0s"),
            ("", "-"),
            ("-5", "-"),
            ("abc", "-"),
            (".5", "-"),
        ] {
            assert_eq!(dur(s), want, "{s:?}");
        }
    }

    #[test]
    fn no_endpoint_is_said_before_any_call() {
        // An empty base never reaches curl.
        assert_eq!(api("", "query", &[]), Err(Unread::NoEndpoint));
    }
}
