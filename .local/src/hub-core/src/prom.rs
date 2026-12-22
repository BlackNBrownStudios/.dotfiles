//! Prometheus answers as flat series. The endpoint is `CC_PROM_URL`, from the environment or
//! else the boards' `~/.config/command-center/env` (stowed from the private overlay, and the
//! file agent-web's unit loads as its EnvironmentFile).

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value;

/// The endpoint settings and the scrape-label strip are agent-core's, the one reader every fleet
/// surface shares (`agent-core prom`, which prom.sh wraps).
pub use agent_core::prom::{config, W};

#[derive(Serialize, Debug, PartialEq, Clone)]
pub struct Series {
    pub labels: BTreeMap<String, String>,
    /// An instant query's value; None for a range or a value that is not a number.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    /// A range query's `[unix seconds, value]` points.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<(f64, f64)>,
}

impl Series {
    /// A label, or "" when the series has none by that name.
    pub fn label(&self, k: &str) -> &str {
        self.labels.get(k).map(String::as_str).unwrap_or("")
    }
}

fn num(v: &Value) -> Option<f64> {
    v.as_str()?.parse::<f64>().ok().filter(|f| f.is_finite())
}

/// A range query's `(start, end, step)` in unix seconds.
pub type Range = (i64, i64, i64);

/// A Prometheus `/api/v1/query(_range)` answer as one Series per result, labels and all.
pub fn flatten(resp: &Value) -> Result<Vec<Series>, String> {
    if resp["status"] != "success" {
        return Err(resp["error"]
            .as_str()
            .unwrap_or("not a Prometheus answer")
            .to_string());
    }
    let result = resp["data"]["result"]
        .as_array()
        .ok_or("the answer has no data.result")?;
    Ok(result
        .iter()
        .map(|r| Series {
            labels: r["metric"]
                .as_object()
                .map(|m| {
                    m.iter()
                        .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
                        .collect()
                })
                .unwrap_or_default(),
            value: r["value"].get(1).and_then(num),
            points: r["values"]
                .as_array()
                .map(|vs| {
                    vs.iter()
                        .filter_map(|p| Some((p.get(0)?.as_f64()?, num(p.get(1)?)?)))
                        .collect()
                })
                .unwrap_or_default(),
        })
        .collect())
}

/// A query of VictoriaMetrics, the long-term copy (2 years) Prometheus remote-writes to: an
/// instant query, or a range `(start, end, step)` in unix seconds. VictoriaMetrics is
/// ClusterIP-only, so it is read through `kube_proxy` (`CC_VM_SERVICE`, `monitoring/victoria-metrics:8428`).
/// A range asks `nocache=1`: with its cache on, VictoriaMetrics rounds a long range's start and
/// end down to the step, so a daily range ends at 00:00 UTC and today's results are missing.
pub fn vm(
    runner: &dyn crate::session_actions::Runner,
    query: &str,
    range: Option<Range>,
) -> Result<Vec<Series>, String> {
    use crate::kube_proxy::{encode, get};
    let path = match range {
        None => format!("/api/v1/query?query={}", encode(query)),
        Some((start, end, step)) => format!(
            "/api/v1/query_range?query={}&start={start}&end={end}&step={step}&nocache=1",
            encode(query)
        ),
    };
    let body = get(runner, "CC_VM_SERVICE", &path)?;
    let v: Value =
        serde_json::from_str(&body).map_err(|e| format!("VictoriaMetrics answer: {e}"))?;
    flatten(&v)
}

/// A board setting that must be set, or why it is not.
pub fn required(key: &str) -> Result<String, String> {
    config(key)
        .ok_or_else(|| format!("{key} is not set: it comes from ~/.config/command-center/env"))
}

/// `CC_PROM_URL`, or why it is missing.
pub fn base() -> Result<String, String> {
    required("CC_PROM_URL")
}

/// GET `<base><path>` with `params` through agent-core's curl call, as JSON. Prometheus and
/// Alertmanager share it.
pub fn get_json(base: &str, path: &str, params: &[(&str, String)]) -> Result<Value, String> {
    let params: Vec<(&str, &str)> = params.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let timeout = agent_core::prom::timeout(agent_core::prom::TIMEOUT_SECS);
    let body = agent_core::prom::curl_get(&format!("{base}{path}"), &params, &timeout)
        .map_err(|e| format!("{base} {e}"))?;
    serde_json::from_str(&body).map_err(|e| format!("{base}: {e}"))
}

/// Ask `<base>/api/v1/<path>` (query or query_range) through curl.
pub fn query(base: &str, path: &str, params: &[(&str, String)]) -> Result<Vec<Series>, String> {
    flatten(&get_json(base, &format!("/api/v1/{path}"), params)?)
}

/// One instant query.
pub fn instant(base: &str, q: &str) -> Result<Vec<Series>, String> {
    query(base, "query", &[("query", q.to_string())])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flattens_an_instant_answer() {
        let v: Value = serde_json::json!({"status": "success", "data": {"resultType": "vector", "result": [
            {"metric": {"__name__": "cc:pool_busy", "pool": "unity"}, "value": [1.7e9, "4"]},
            {"metric": {"__name__": "cc:pool_busy", "pool": "x"}, "value": [1.7e9, "NaN"]}
        ]}});
        let s = flatten(&v).unwrap();
        assert_eq!(s[0].labels["pool"], "unity");
        assert_eq!(s[0].value, Some(4.0));
        assert_eq!(
            s[1].value, None,
            "NaN is no number, and JSON cannot carry it"
        );
        assert!(s[0].points.is_empty());
    }

    #[test]
    fn flattens_a_range_answer() {
        let v: Value = serde_json::json!({"status": "success", "data": {"resultType": "matrix", "result": [
            {"metric": {"domain": "ci"}, "values": [[100.0, "0"], [700.0, "2"]]}
        ]}});
        let s = flatten(&v).unwrap();
        assert_eq!(s[0].points, vec![(100.0, 0.0), (700.0, 2.0)]);
        assert_eq!(s[0].value, None);
    }

    #[test]
    fn an_error_answer_is_an_error() {
        let v: Value = serde_json::json!({"status": "error", "error": "parse error"});
        assert_eq!(flatten(&v), Err("parse error".into()));
        assert!(flatten(&serde_json::json!("<html>")).is_err());
    }
}
