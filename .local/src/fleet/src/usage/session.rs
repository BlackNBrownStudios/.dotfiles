//! One session's usage, joined from Prometheus and its transcript: `agent-usage session`, and what
//! `backfill` writes into a registry row.

use std::collections::BTreeSet;
use std::path::Path;

use agent_core::fmt::{dur_secs, tokens, usd};

use super::transcript::{self, Tokens, Transcript};
use crate::json::{self, Value};

/// What Claude Code's own metrics say of a session, every thread counted.
pub struct Metrics {
    tokens: Tokens,
    models: BTreeSet<String>,
    /// Dollars per model, in the order answered; none when Prometheus has tokens but no cost yet.
    cost: Vec<(String, f64)>,
}

/// A session's usage: Prometheus's figures when it has them, else the transcript's.
pub struct Usage {
    id: String,
    metrics: Option<Metrics>,
    pub transcript: Option<Transcript>,
}

/// Seconds a query may take when `PROM_TIMEOUT` does not say: every caller has the transcript to
/// fall back on, so none waits on a Prometheus it cannot reach off the LAN.
const PROM_TIMEOUT: &str = "3"; // mechanism: a guard on an unreachable Prometheus

/// How far back a session's counters are read: Prometheus keeps a week.
const RANGE: &str = "7d"; // mechanism: the store's own retention

/// `prom::q`'s wait set for this process, unless the caller set one.
pub fn bound_queries() {
    if crate::var("PROM_TIMEOUT").is_empty() {
        std::env::set_var("PROM_TIMEOUT", PROM_TIMEOUT);
    }
}

/// `sum by (label)` of a counter's peak for this session. The peak, not the instant value: an ended
/// session's series go stale after 5 minutes and read 0, and `increase()` drops each series' first
/// sample. A counter reset (27 of 4,238 series in a week) loses what came before it, about 0.35% of
/// the week's cost.
fn peaks(label: &str, metric: &str, id: &str) -> Vec<(String, f64)> {
    let range = Some(crate::var("PROM_SESSION_RANGE")).filter(|r| !r.is_empty());
    let range = range.as_deref().unwrap_or(RANGE);
    let query =
        format!("sum by ({label}) (max_over_time({metric}{{session_id=\"{id}\"}}[{range}]))");
    let answer = agent_core::prom::q(&query, None).unwrap_or_default();
    series(&json::parse(&answer).unwrap_or(Value::Null), label)
}

/// Each series of an instant answer as its `label` (`-` for none) and value.
fn series(answer: &Value, label: &str) -> Vec<(String, f64)> {
    let result = answer.at("data").at("result").items();
    result
        .iter()
        .filter_map(|s| {
            let v = s.at("value").items().get(1)?.as_str()?.parse().ok()?;
            Some((json::or_dash(s.at("metric").at(label)), v))
        })
        .collect()
}

/// The session's metrics, or `None` when Prometheus does not answer or never saw it.
fn metrics(id: &str) -> Option<Metrics> {
    const TOKENS: &str = "claude_code_token_usage_tokens_total";
    let by_type = peaks("type", TOKENS, id);
    if by_type.is_empty() {
        return None;
    }
    let of = |kind: &str| {
        by_type
            .iter()
            .find(|(k, _)| k == kind)
            .map_or(0.0, |(_, v)| v.trunc())
    };
    let models = peaks("model", TOKENS, id).into_iter().map(|(m, _)| m);
    Some(Metrics {
        tokens: Tokens {
            input: of("input"),
            output: of("output"),
            cache_creation: of("cacheCreation"),
            cache_read: of("cacheRead"),
        },
        models: models.filter(|m| m != "-").collect(),
        cost: peaks("model", "claude_code_cost_usage_USD_total", id),
    })
}

/// `n` to 10 significant digits (`%.10g`), so a sum of floats prints as the dollars it is.
fn round10(n: f64) -> f64 {
    format!("{n:.9e}").parse().unwrap_or(n)
}

impl Usage {
    /// Session `id`'s usage. The transcript is always read: it alone has the wall time, the request
    /// count and the first request.
    pub fn of(root: &Path, id: &str) -> Usage {
        let transcript = transcript::path_of(root, id).and_then(|p| transcript::read(&p).ok());
        Usage {
            id: id.into(),
            metrics: metrics(id),
            transcript,
        }
    }

    /// Whether Claude Code reported it, so every thread is counted.
    pub fn measured(&self) -> bool {
        self.metrics.is_some()
    }

    fn tokens(&self) -> Tokens {
        match (&self.metrics, &self.transcript) {
            (Some(m), _) => m.tokens,
            (None, Some(t)) => t.tokens,
            (None, None) => Tokens::default(),
        }
    }

    fn models(&self) -> Vec<String> {
        let measured = self.metrics.iter().map(|m| &m.models);
        let read = self.transcript.iter().map(|t| &t.models);
        let found = measured.chain(read).find(|m| !m.is_empty());
        found.into_iter().flatten().cloned().collect()
    }

    /// The dollars reported, `None` when none were: never $0, never an estimate.
    fn cost(&self) -> Option<f64> {
        let by_model = &self.metrics.as_ref()?.cost;
        (!by_model.is_empty()).then(|| round10(by_model.iter().map(|(_, usd)| usd).sum()))
    }

    fn duration_s(&self) -> i64 {
        self.transcript.as_ref().map_or(0, |t| t.duration_s)
    }

    fn requests(&self) -> usize {
        self.transcript.as_ref().map_or(0, |t| t.requests)
    }

    fn first_request(&self) -> Value {
        self.transcript
            .as_ref()
            .map_or(Value::Null, |t| t.first.json())
    }

    /// The record `session --json` prints; the session-register hook and `backfill` store its
    /// fields in the registry.
    pub fn json(&self) -> Value {
        let source = match self.measured() {
            true => "otel",
            false => "transcript",
        };
        let by_model = match self.cost() {
            None => Value::Null,
            Some(_) => {
                let cost = &self.metrics.as_ref().expect("a cost is a metric").cost;
                let cents = |v: f64| Value::Num((v * 1e4).round() / 1e4);
                Value::obj(cost.iter().map(|(m, v)| (m.as_str(), cents(*v))).collect())
            }
        };
        let t = self.tokens();
        let models = self.models().into_iter().map(Value::Str).collect();
        Value::obj(vec![
            ("session_id", Value::Str(self.id.clone())),
            ("cost_usd", self.cost().map_or(Value::Null, Value::Num)),
            ("usage_source", Value::Str(source.into())),
            ("usage_partial", Value::Bool(!self.measured())),
            ("duration_s", Value::Num(self.duration_s() as f64)),
            ("requests", json::count(self.requests())),
            ("models", Value::Arr(models)),
            ("cost_by_model", by_model),
            (
                "tokens",
                Value::obj(vec![
                    ("input", Value::Num(t.input)),
                    ("output", Value::Num(t.output)),
                    ("cacheCreation", Value::Num(t.cache_creation)),
                    ("cacheRead", Value::Num(t.cache_read)),
                    ("total", Value::Num(t.total())),
                ]),
            ),
            ("first_request", self.first_request()),
        ])
    }

    /// What `session` prints for a person.
    fn text(&self) -> String {
        let t = self.tokens();
        let n = |v: f64| tokens(Some(v));
        let models = self.models().join(",");
        let mut out = format!("session   {}\n", self.id);
        out += &format!(
            "models    {}\n",
            if models.is_empty() { "-" } else { &models }
        );
        out += &format!(
            "tokens    in {}  out {}  cacheWrite {}  cacheRead {}  (total {})\n",
            n(t.input),
            n(t.output),
            n(t.cache_creation),
            n(t.cache_read),
            n(t.total())
        );
        out += &format!("requests  {}\n", self.requests());
        out += &format!("duration  {}\n", dur_secs(self.duration_s() as f64));
        if let first @ Value::Obj(_) = self.first_request() {
            let parts: Vec<String> = match first.at("parts") {
                Value::Obj(kv) => kv
                    .iter()
                    .map(|(p, n)| format!("{p} {}", n.text()))
                    .collect(),
                _ => Vec::new(),
            };
            out += &format!(
                "first req {} chars; {} tools\n",
                parts.join(", "),
                first.at("tools").text()
            );
        }
        out += &match (self.measured(), self.cost()) {
            (_, Some(c)) => {
                format!(
                    "cost      {}  (reported by Claude Code, incl. subagents)\n",
                    usd(c)
                )
            }
            (true, None) => {
                "cost      -  (Claude Code reported no cost for this session yet)\n".into()
            }
            (false, None) => {
                "cost      -  (no telemetry for this session; tokens above are main thread only)\n"
                    .into()
            }
        };
        out
    }
}

/// `session <id> [--json]`.
pub fn run(argv: &[String]) -> i32 {
    let a = match super::args(argv, &[], &["--json"]) {
        Ok(a) => a,
        Err(rc) => return rc,
    };
    if a.what.is_empty() {
        return super::usage("session <id> [--json]");
    }
    bound_queries();
    let u = Usage::of(&super::registry::root(), &a.what);
    super::put(&match a.has("--json") {
        true => u.json().to_json() + "\n",
        false => u.text(),
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn read(input: f64, models: &[&str]) -> Transcript {
        Transcript {
            tokens: Tokens {
                input,
                ..Default::default()
            },
            requests: 2,
            models: models.iter().map(|m| m.to_string()).collect(),
            duration_s: 3700,
            ..Default::default()
        }
    }

    /// A usage with nothing queried.
    pub fn usage(metrics: Option<Metrics>, transcript: Option<Transcript>) -> Usage {
        Usage {
            id: "x".into(),
            metrics,
            transcript,
        }
    }

    pub fn measured(cost: &[(&str, f64)]) -> Option<Metrics> {
        Some(Metrics {
            tokens: Tokens {
                input: 10.0,
                output: 5.0,
                ..Default::default()
            },
            models: BTreeSet::new(),
            cost: cost.iter().map(|(m, v)| (m.to_string(), *v)).collect(),
        })
    }

    #[test]
    fn metrics_win_over_the_transcript_and_cost_is_split_by_model() {
        let u = usage(
            measured(&[("m2", 0.1), ("m1", 0.20004)]),
            Some(read(1.0, &["m1"])),
        );
        assert_eq!(
            u.json().to_json(),
            r#"{"session_id":"x","cost_usd":0.30004,"usage_source":"otel","usage_partial":false,"duration_s":3700,"requests":2,"models":["m1"],"cost_by_model":{"m2":0.1,"m1":0.2},"tokens":{"input":10,"output":5,"cacheCreation":0,"cacheRead":0,"total":15},"first_request":null}"#
        );
    }

    #[test]
    fn no_cost_is_null_and_words_never_zero_dollars() {
        for (m, said) in [(None, "no telemetry"), (measured(&[]), "reported no cost")] {
            let u = usage(m, Some(read(1.0, &[])));
            assert_eq!(*u.json().at("cost_usd"), Value::Null);
            assert_eq!(*u.json().at("cost_by_model"), Value::Null);
            assert!(
                u.text().contains(said) && !u.text().contains('$'),
                "{}",
                u.text()
            );
        }
    }

    #[test]
    fn a_session_nobody_recorded_is_all_zero_and_partial() {
        let u = usage(None, None);
        assert_eq!(*u.json().at("usage_partial"), Value::Bool(true));
        assert!(u.text().contains("models    -\n"));
    }

    #[test]
    fn a_series_with_no_label_is_a_dash_and_no_vector_is_nothing() {
        let a = json::parse(r#"{"data":{"result":[{"metric":{"model":"m"},"value":[0,"1.5"]},{"metric":{},"value":[0,"2"]}]}}"#).unwrap();
        assert_eq!(
            series(&a, "model"),
            [("m".to_string(), 1.5), ("-".into(), 2.0)]
        );
        assert!(series(&Value::Null, "model").is_empty());
    }
}
