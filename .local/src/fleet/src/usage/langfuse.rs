//! Tool latency and execution errors from Langfuse; gateway cost counts only litellm_request.
use crate::json::{self, Value};
use std::io::Write;
use std::process::{Command, Stdio};

const EXEC: &str = "claude_code.tool.execution";
const GATEWAY: &str = "litellm_request";
const TAGS: &str = "attributes.langfuse.trace.tags";
const ROW_LIMIT: usize = 1000; // mechanism: Langfuse's metrics maximum and observations page size.
const MAX_PAGES: usize = 20; // mechanism: the existing 20,000-error page bound; truncated marks partial counts.

fn setting(name: &str) -> String {
    let value = crate::var(name);
    if !value.is_empty() {
        return value;
    }
    let home = crate::var("HOME");
    let dir = crate::var("AGENTCTL_CONF_DIR");
    let dir = if dir.is_empty() {
        format!("{home}/.config/agentctl/agents")
    } else {
        dir
    };
    let text = std::fs::read_to_string(format!("{dir}/nightly-measure.conf")).unwrap_or_default();
    agent_core::conf::kv(&text, &[name], &home)
        .remove(name)
        .unwrap_or_default()
}
fn key_file() -> Result<String, String> {
    let path = setting("SO_LF_KEY_FILE");
    if path.is_empty() {
        return Err("no key file (SO_LF_KEY_FILE, or the nightly-measure conf)".into());
    }
    Ok(path
        .strip_prefix("~/")
        .map_or_else(|| path.clone(), |r| format!("{}/{r}", crate::var("HOME"))))
}
/// LF_CURL is shlex words: quotes group without expansion.
fn command_words(text: &str) -> Result<Vec<String>, String> {
    let (mut words, mut word, mut quote, mut started) = (vec![], String::new(), None, false);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (None, ' ' | '\t' | '\r' | '\n') => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            (None, '\'' | '"') => {
                quote = Some(c);
                started = true;
            }
            (Some(q), c) if q == c => quote = None,
            (None, '\\') => {
                word.push(chars.next().ok_or("LF_CURL: trailing escape")?);
                started = true;
            }
            (Some('"'), '\\') => {
                if chars.peek().is_some_and(|c| matches!(c, '"' | '\\')) {
                    word.push(chars.next().unwrap());
                } else {
                    word.push(c);
                }
            }
            _ => {
                word.push(c);
                started = true;
            }
        }
    }
    if quote.is_some() {
        return Err("LF_CURL: unclosed quote".into());
    }
    if started {
        words.push(word);
    }
    if words.is_empty() {
        return Err("LF_CURL: empty command".into());
    }
    Ok(words)
}
struct Client {
    url: String,
    key: String,
    since: String,
    until: String,
    curl: Vec<String>,
}
impl Client {
    fn new(since: String, until: String) -> Result<Self, String> {
        let url = setting("SO_LF_URL");
        if url.is_empty() {
            return Err("no URL (SO_LF_URL, or the nightly-measure conf)".into());
        }
        let file = key_file()?;
        let key = std::fs::read_to_string(&file)
            .unwrap_or_default()
            .trim()
            .to_string();
        if key.is_empty() {
            return Err(format!(
                "no key ({file} is missing, unreadable or blank: fleet-node files)"
            ));
        }
        let curl = std::env::var("LF_CURL").unwrap_or_else(|_| "curl".into());
        Ok(Self {
            url: url.trim_end_matches('/').into(),
            key,
            since,
            until,
            curl: command_words(&curl)?,
        })
    }
    fn get(&self, path: &str, params: &[(&str, String)]) -> Result<Value, String> {
        // Preserve the reader's 60s curl timeout and 65s process deadline, including fake transports.
        let mut cmd = Command::new("timeout");
        cmd.arg("65")
            .args(&self.curl)
            .args([
                "-sS",
                "--fail-with-body",
                "-K",
                "-",
                "--max-time",
                "60",
                "-G",
            ])
            .arg(format!("{}{path}", self.url));
        for (key, value) in params {
            cmd.arg("--data-urlencode").arg(format!("{key}={value}"));
        }
        let mut child = crate::spawn(
            cmd.stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped()),
        )
        .map_err(|e| format!("{}: {e}", self.curl[0]))?;
        // Credentials stay on stdin, never in argv or the returned diagnostic.
        let wrote = child
            .stdin
            .take()
            .unwrap()
            .write_all(format!("user = \"{}\"\n", self.key).as_bytes());
        let out = child
            .wait_with_output()
            .map_err(|e| format!("{path}: {e}"))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            let err = err.trim();
            let tail = err
                .chars()
                .skip(err.chars().count().saturating_sub(200))
                .collect::<String>();
            return Err(format!(
                "{path}: curl exit {}, {tail}",
                out.status.code().unwrap_or(1)
            ));
        }
        wrote.map_err(|e| format!("{path}: stdin: {e}"))?;
        let body = String::from_utf8_lossy(&out.stdout);
        json::parse(&body).ok_or_else(|| {
            format!(
                "{path}: not JSON: {}",
                body.chars().take(100).collect::<String>()
            )
        })
    }
    fn metrics(
        &self,
        measures: &[(&str, &str)],
        dims: &[&str],
        column: &str,
        values: &[&str],
    ) -> Result<Vec<Value>, String> {
        let filters = Value::obj(vec![
            ("column", Value::Str(column.into())),
            ("operator", Value::Str("any of".into())),
            (
                "value",
                Value::Arr(values.iter().map(|v| Value::Str((*v).into())).collect()),
            ),
            ("type", Value::Str("stringOptions".into())),
        ]);
        let metrics = measures
            .iter()
            .map(|(m, a)| {
                Value::obj(vec![
                    ("measure", Value::Str((*m).into())),
                    ("aggregation", Value::Str((*a).into())),
                ])
            })
            .collect();
        let dimensions = dims
            .iter()
            .map(|d| Value::obj(vec![("field", Value::Str((*d).into()))]))
            .collect();
        let query = Value::obj(vec![
            ("view", Value::Str("observations".into())),
            ("timeDimension", Value::Null),
            ("filters", Value::Arr(vec![filters])),
            ("metrics", Value::Arr(metrics)),
            ("dimensions", Value::Arr(dimensions)),
            ("fromTimestamp", Value::Str(self.since.clone())),
            ("toTimestamp", Value::Str(self.until.clone())),
            (
                "config",
                Value::obj(vec![("row_limit", json::count(ROW_LIMIT))]),
            ),
        ]);
        let answer = self.get("/api/public/v2/metrics", &[("query", query.to_json())])?;
        let rows = answer.at("data").items();
        validate_numbers(rows, measures)?;
        Ok(rows.to_vec())
    }
    fn errors_by(&self, name: &str, key: &str, tag: Option<&str>) -> Result<Errors, String> {
        let mut errors = Errors::default();
        let mut cursor = String::new();
        for _ in 0..MAX_PAGES {
            let mut params = vec![
                ("name", name.into()),
                ("level", "ERROR".into()),
                ("fields", "core,metadata".into()),
                ("limit", ROW_LIMIT.to_string()),
                ("fromStartTime", self.since.clone()),
                ("toStartTime", self.until.clone()),
            ];
            if !cursor.is_empty() {
                params.push(("cursor", cursor));
            }
            let page = self.get("/api/public/v2/observations", &params)?;
            errors.add(page.at("data").items(), key, tag);
            cursor = page
                .at("meta")
                .at("cursor")
                .as_str()
                .unwrap_or_default()
                .into();
            if cursor.is_empty() {
                return Ok(errors);
            }
        }
        errors.truncated = true;
        Ok(errors)
    }
}
fn validate_numbers(rows: &[Value], measures: &[(&str, &str)]) -> Result<(), String> {
    for row in rows {
        for (measure, aggregation) in measures {
            let field = format!("{aggregation}_{measure}");
            let value = row.at(&field);
            if !value.truthy() || value.as_str() == Some("") {
                continue;
            }
            let number = value
                .as_f64()
                .or_else(|| value.as_str()?.trim().parse::<f64>().ok());
            if !number.is_some_and(f64::is_finite) {
                return Err(format!("metrics: {field} is not a finite number"));
            }
        }
    }
    Ok(())
}
fn number(row: &Value, key: &str) -> f64 {
    let v = row.at(key);
    v.as_f64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .unwrap_or(0.0)
}
fn round4(n: f64) -> f64 {
    format!("{n:.4}").parse().unwrap_or(n)
}
fn share(part: f64, whole: f64) -> Value {
    if whole == 0.0 {
        Value::Null
    } else {
        Value::Num(round4(part / whole))
    }
}
#[derive(Default)]
struct Errors {
    counts: Vec<(String, usize)>,
    tagged: Vec<(String, usize)>,
    truncated: bool,
}
impl Errors {
    fn add(&mut self, rows: &[Value], key: &str, tag: Option<&str>) {
        for row in rows {
            let md = row.at("metadata");
            let name = md
                .at(key)
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or("unknown");
            count(&mut self.counts, name);
            if tag.is_some_and(|t| md.at(TAGS).items().iter().any(|v| v.as_str() == Some(t))) {
                count(&mut self.tagged, name);
            }
        }
    }
}
fn count(counts: &mut Vec<(String, usize)>, name: &str) {
    if let Some((_, n)) = counts.iter_mut().find(|(k, _)| k == name) {
        *n += 1;
    } else {
        counts.push((name.into(), 1));
    }
}
fn counts(mut values: Vec<(String, usize)>) -> Value {
    values.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    Value::Obj(
        values
            .into_iter()
            .map(|(k, n)| (k, json::count(n)))
            .collect(),
    )
}
fn tool_name(name: &str) -> bool {
    if name == "AskUserQuestion" || name == "ExitPlanMode" {
        return false;
    }
    if let Some(suffix) = name.strip_prefix("mcp__") {
        return !suffix.is_empty() && !suffix.contains('\n');
    }
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_uppercase())
        && name.len() > 1
        && chars.all(|c| c.is_ascii_alphanumeric())
}
fn tools(rows: &[Value]) -> Result<Value, String> {
    if rows.len() >= ROW_LIMIT {
        return Err(format!(
            "{ROW_LIMIT} span names or more: the tool ranking would be partial"
        ));
    }
    let mut out: Vec<Value> = rows
        .iter()
        .filter(|r| tool_name(r.at("name").as_str().unwrap_or_default()))
        .map(|r| {
            Value::obj(vec![
                ("tool", r.at("name").clone()),
                ("calls", Value::Num(number(r, "count_count").trunc())),
                (
                    "p50_ms",
                    Value::Num(number(r, "p50_latency").round_ties_even()),
                ),
                (
                    "p95_ms",
                    Value::Num(number(r, "p95_latency").round_ties_even()),
                ),
                (
                    "total_s",
                    Value::Num((number(r, "sum_latency") / 1000.0).round_ties_even()),
                ),
            ])
        })
        .collect();
    out.sort_by(|a, b| b.at("total_s").f().total_cmp(&a.at("total_s").f()));
    out.truncate(20);
    Ok(Value::Arr(out))
}
fn tool_errors(rows: &[Value], errors: Errors) -> Value {
    let mut levels: Vec<(Value, f64)> = vec![];
    for row in rows {
        let level = row.at("level");
        let n = number(row, "count_count").trunc();
        if let Some((_, count)) = levels.iter_mut().find(|(l, _)| l == level) {
            *count = n;
        } else {
            levels.push((level.clone(), n));
        }
    }
    let total = levels.iter().map(|(_, n)| n).sum();
    let failed = levels
        .iter()
        .find(|(l, _)| l.as_str() == Some("ERROR"))
        .map_or(0.0, |(_, n)| *n);
    Value::obj(vec![
        ("executions", Value::Num(total)),
        ("errors", Value::Num(failed)),
        ("share", share(failed, total)),
        ("by_class", counts(errors.counts)),
        ("truncated", Value::Bool(errors.truncated)),
    ])
}
fn model_row() -> Value {
    Value::obj(
        ["calls", "errors", "cost_usd", "tokens", "p95_ms"]
            .iter()
            .map(|k| (*k, Value::Num(0.0)))
            .collect(),
    )
}
fn add_model(model: &mut Value, row: &Value) {
    let n = number(row, "count_count").trunc();
    let failed = row.at("level").as_str() == Some("ERROR");
    for (key, value) in [
        ("calls", n),
        ("errors", if failed { n } else { 0.0 }),
        ("cost_usd", number(row, "sum_totalCost")),
        ("tokens", number(row, "sum_totalTokens").trunc()),
    ] {
        model.put(key, Value::Num(model.at(key).f() + value));
    }
    if !failed {
        model.put(
            "p95_ms",
            Value::Num(
                model
                    .at("p95_ms")
                    .f()
                    .max(number(row, "p95_latency").round_ties_even()),
            ),
        );
    }
}
fn gateway(rows: &[Value], errors: Errors) -> Value {
    let mut models: Vec<(String, Value)> = vec![];
    for row in rows {
        let name = row
            .at("providedModelName")
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("unknown");
        let i = models
            .iter()
            .position(|(k, _)| k == name)
            .unwrap_or_else(|| {
                models.push((name.into(), model_row()));
                models.len() - 1
            });
        add_model(&mut models[i].1, row);
    }
    for (_, model) in &mut models {
        model.put("cost_usd", Value::Num(round4(model.at("cost_usd").f())));
    }
    let sum = |key| models.iter().map(|(_, m)| m.at(key).f()).sum::<f64>();
    let (calls, failed, cost, tokens) = (
        sum("calls"),
        sum("errors"),
        round4(sum("cost_usd")),
        sum("tokens"),
    );
    models.sort_by(|(_, a), (_, b)| b.at("cost_usd").f().total_cmp(&a.at("cost_usd").f()));
    Value::obj(vec![
        ("calls", Value::Num(calls)),
        ("errors", Value::Num(failed)),
        ("error_share", share(failed, calls)),
        ("cost_usd", Value::Num(cost)),
        ("tokens", Value::Num(tokens)),
        ("by_model", Value::Obj(models)),
        ("by_error", counts(errors.counts)),
        ("probe_by_error", counts(errors.tagged)),
        ("truncated", Value::Bool(errors.truncated)),
    ])
}
fn has_errors(rows: &[Value]) -> bool {
    rows.iter()
        .any(|r| r.at("level").as_str() == Some("ERROR") && number(r, "count_count").trunc() != 0.0)
}
fn report(c: &Client) -> Result<Value, String> {
    let tool_rows = c.metrics(
        &[
            ("count", "count"),
            ("latency", "p50"),
            ("latency", "p95"),
            ("latency", "sum"),
        ],
        &["name"],
        "environment",
        &["claude-code", "claude-agentctl", "default"],
    )?;
    let tools = tools(&tool_rows)?;
    let levels = c.metrics(&[("count", "count")], &["level"], "name", &[EXEC])?;
    let errors = if has_errors(&levels) {
        c.errors_by(EXEC, "attributes.error_class", None)?
    } else {
        Errors::default()
    };
    let tool_errors = tool_errors(&levels, errors);
    let gateway_rows = c.metrics(
        &[
            ("count", "count"),
            ("totalCost", "sum"),
            ("totalTokens", "sum"),
            ("latency", "p95"),
        ],
        &["providedModelName", "level"],
        "name",
        &[GATEWAY],
    )?;
    let errors = if has_errors(&gateway_rows) {
        c.errors_by(GATEWAY, "attributes.error.type", Some("probe"))?
    } else {
        Errors::default()
    };
    let gateway = gateway(&gateway_rows, errors);
    if tool_errors.at("executions").f() != 0.0 && tools.items().is_empty() {
        return Err(
            "tools ran but no tool span matched: is an environment missing from the filter?".into(),
        );
    }
    Ok(Value::obj(vec![
        ("tools", tools),
        ("tool_errors", tool_errors),
        ("gateway", gateway),
    ]))
}
fn utc(text: &str) -> Option<String> {
    let day = text.get(..10)?;
    let epoch_day = crate::clock::day_num(day)?;
    if !crate::clock::utc_z(epoch_day * 86400).starts_with(day) {
        return None;
    }
    let rest = if text.len() == 10 {
        "00:00:00"
    } else {
        text.get(11..)?
    };
    let zone_start = rest.find(['Z', '+', '-']).unwrap_or(rest.len());
    let (time, zone) = rest.split_at(zone_start);
    let civil = time.split_once(['.', ',']).map_or(time, |(t, _)| t);
    if let Some(fraction) = time.get(civil.len() + 1..) {
        if fraction.is_empty() || !fraction.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
    }
    let parts: Vec<_> = civil.split(':').collect();
    if !(1..=3).contains(&parts.len()) || parts.iter().any(|p| p.len() != 2) {
        return None;
    }
    let hour: u32 = parts[0].parse().ok()?;
    let minute: u32 = parts.get(1).unwrap_or(&"0").parse().ok()?;
    let second: u32 = parts.get(2).unwrap_or(&"0").parse().ok()?;
    if hour >= 24 || minute >= 60 || second >= 60 {
        return None;
    }
    let zone = zone_text(zone)?;
    crate::clock::iso_epoch(&format!("{day}T{hour:02}:{minute:02}:{second:02}{zone}"))
        .map(crate::clock::utc_z)
}
fn zone_text(zone: &str) -> Option<String> {
    if zone.is_empty() || zone == "Z" {
        return Some(zone.into());
    }
    let sign = zone.get(..1)?;
    if sign != "+" && sign != "-" {
        return None;
    }
    let digits = zone[1..].replace(':', "");
    let digits = if digits.len() == 2 {
        format!("{digits}00")
    } else {
        digits
    };
    if digits.len() != 4 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let hour: u32 = digits[..2].parse().ok()?;
    let minute: u32 = digits[2..].parse().ok()?;
    if hour >= 24 || minute >= 60 {
        return None;
    }
    Some(format!("{sign}{digits}"))
}
/// `agent-usage langfuse --since ISO --until ISO`, or `--key-file`.
pub fn run(args: &[String]) -> i32 {
    let (mut since, mut until, mut key) = (None, None, false);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let (flag, inline) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(k, v)| (k, Some(v)));
        match flag {
            "--key-file" if inline.is_none() => key = true,
            "--since" | "--until" => {
                let value = inline
                    .or_else(|| args.next().map(String::as_str))
                    .and_then(utc);
                if value.is_none() {
                    return super::usage("langfuse: expected an ISO date after --since or --until");
                }
                if flag == "--since" {
                    since = value;
                } else {
                    until = value;
                }
            }
            "--help" | "-h" => {
                return super::put(
                    "usage: agent-usage langfuse --since ISO --until ISO | --key-file\n",
                )
            }
            _ => return super::usage("langfuse --since ISO --until ISO | --key-file"),
        }
    }
    let result = if key {
        key_file()
    } else {
        let (Some(since), Some(until)) = (since, until) else {
            return super::usage("langfuse: --since and --until are required");
        };
        Client::new(since, until)
            .and_then(|c| report(&c))
            .map(|v| v.to_json())
    };
    match result {
        Ok(out) => super::put(&format!("{out}\n")),
        Err(e) => {
            eprintln!("langfuse: {e}");
            1
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn v(s: &str) -> Value {
        json::parse(s).unwrap()
    }
    #[test]
    fn ranking_omits_human_waits_and_keeps_python_tie_rounding() {
        let rows = v(
            r#"[{"name":"Read","count_count":"2","p50_latency":2.5,"p95_latency":3.5,"sum_latency":2500},{"name":"Bash","sum_latency":9500},{"name":"ExitPlanMode","sum_latency":999999},{"name":"claude_code.llm_request"},{"name":"Plugin.load"},{"name":"A"}]"#,
        );
        let rank = tools(rows.items()).unwrap();
        assert_eq!(rank.items().len(), 2);
        assert_eq!(rank.items()[0].at("tool"), &Value::Str("Bash".into()));
        assert_eq!(rank.items()[1].at("p50_ms").f(), 2.0);
        assert_eq!(rank.items()[1].at("p95_ms").f(), 4.0);
        assert_eq!(rank.items()[1].at("total_s").f(), 2.0);
        assert!(tools(&vec![Value::Null; ROW_LIMIT]).is_err());
        assert!(tool_name("mcp__x__y"));
        assert!(!tool_name("mcp__"));
    }
    #[test]
    fn gateway_excludes_failed_latency_and_counts_models_once() {
        let rows = v(
            r#"[{"providedModelName":"a","level":"DEFAULT","count_count":"9","sum_totalCost":0.5,"sum_totalTokens":"100","p95_latency":200},{"providedModelName":"a","level":"ERROR","count_count":1,"p95_latency":900},{"providedModelName":"b","level":"DEFAULT","count_count":2,"sum_totalCost":0.00006}]"#,
        );
        let out = gateway(rows.items(), Errors::default());
        assert_eq!(out.at("calls").f(), 12.0);
        assert_eq!(out.at("errors").f(), 1.0);
        assert_eq!(out.at("by_model").at("a").at("p95_ms").f(), 200.0);
        assert_eq!(out.at("tokens").f(), 100.0);
        assert_eq!(out.at("cost_usd").f(), 0.5001);
        assert_eq!(out.at("error_share").f(), 0.0833);
        assert_eq!(
            gateway(&[], Errors::default()).at("error_share"),
            &Value::Null
        );
    }
    #[test]
    fn errors_count_every_page_and_probe_is_a_subset() {
        let mut errors = Errors::default();
        errors.add(v(r#"[{"metadata":{"type":"bad","attributes.langfuse.trace.tags":["probe"]}},{"metadata":{}}]"#).items(), "type", Some("probe"));
        errors.add(
            v(r#"[{"metadata":{"type":"bad"}}]"#).items(),
            "type",
            Some("probe"),
        );
        assert_eq!(counts(errors.counts).to_json(), r#"{"bad":2,"unknown":1}"#);
        assert_eq!(counts(errors.tagged).to_json(), r#"{"bad":1}"#);
        let levels =
            v(r#"[{"level":"DEFAULT","count_count":97},{"level":"ERROR","count_count":3}]"#);
        assert_eq!(
            tool_errors(levels.items(), Errors::default())
                .at("share")
                .f(),
            0.03
        );
        assert_eq!(
            tool_errors(&[], Errors::default()).at("share"),
            &Value::Null
        );
    }
    #[test]
    fn date_offsets_and_fractions_become_whole_utc_seconds() {
        assert_eq!(
            utc("2026-01-01T00:00:00-08:00").as_deref(),
            Some("2026-01-01T08:00:00Z")
        );
        assert_eq!(
            utc("2026-01-01T00:00:00.123Z").as_deref(),
            Some("2026-01-01T00:00:00Z")
        );
        assert_eq!(utc("2026-13-01T00:00:00Z"), None);
        assert_eq!(utc("2026-01-01T25:00:00Z"), None);
        assert_eq!(utc("not-a-date"), None);
        assert_eq!(utc("2026-02-30T00:00:00Z"), None);
        assert_eq!(utc("2026-01-01T00:00:00+24:00"), None);
        assert_eq!(
            utc("2026-01-01T00:00-08:00").as_deref(),
            Some("2026-01-01T08:00:00Z")
        );
    }
    #[test]
    fn malformed_metrics_are_unreadable_instead_of_zero() {
        let fields = &[("count", "count")];
        assert!(validate_numbers(v(r#"[{"count_count":"oops"}]"#).items(), fields).is_err());
        assert!(validate_numbers(v(r#"[{"count_count":"NaN"}]"#).items(), fields).is_err());
        assert!(validate_numbers(
            v(r#"[{"count_count":""},{"count_count":null},{},{"count_count":"2"}]"#).items(),
            fields
        )
        .is_ok());
    }
    #[test]
    fn transport_words_preserve_quoted_paths_without_expansion() {
        assert_eq!(
            command_words("'a b' --opt \"$HOME\" c\\ d").unwrap(),
            vec!["a b", "--opt", "$HOME", "c d"]
        );
        assert!(command_words("'unclosed").is_err());
        assert!(command_words("").is_err());
    }
}
