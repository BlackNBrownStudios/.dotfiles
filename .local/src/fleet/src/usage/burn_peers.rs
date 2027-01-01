//! Transcript shards from the fleet peers. Each worker scans once while the local scan runs.

use std::process::{Command, Output, Stdio};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use fleet_base::json::{self, Value};

use super::burn_scan::{COUNTERS, SUMS};
// measured: the previous scanner took 26s and 39s on two peers for seven days, 2026-12-16.
// The existing peer deadline is one minute plus twenty seconds per day, shared with roster lookup.
const PEER_BASE: u64 = 60; // mechanism: preserve the existing roster/transport deadline
const PEER_PER_DAY: f64 = 20.0; // mechanism: scan deadline scales with the measured window work

pub struct Peers {
    pending: Vec<(String, JoinHandle<std::io::Result<Output>>)>,
    unread: Value,
}

pub fn start(start: f64, end: f64) -> Peers {
    let mut peers = Peers {
        pending: Vec::new(),
        unread: Value::Obj(Vec::new()),
    };
    let deadline = Instant::now()
        + Duration::from_secs_f64(
            (PEER_BASE as f64 + PEER_PER_DAY * (end - start) / 86400.0).max(0.0),
        );
    let paths = match fleet_base::checkout::local() {
        Ok(p) => p,
        Err(e) => {
            peers.unread.put("roster", Value::Str(e));
            return peers;
        }
    };
    let hosts = match peer_names() {
        Ok(h) => h,
        Err(e) => {
            peers.unread.put("roster", Value::Str(e));
            return peers;
        }
    };
    let runner = std::env::var("BURN_PEER_RUN")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            agent_core::conf::shell_quote(&paths.join("bin/fleet-host-run").to_string_lossy())
        });
    launch(&mut peers, hosts, &runner, deadline, start, end);
    peers
}

fn peer_names() -> Result<Vec<String>, String> {
    if let Some(lister) = std::env::var("BURN_PEERS").ok().filter(|s| !s.is_empty()) {
        return roster(fleet_base::output(
            Command::new("timeout")
                .arg(PEER_BASE.to_string())
                .args(["sh", "-c", &lister])
                .stdin(Stdio::null()),
        ));
    }
    let cfg = fleet_store::hosts::Cfg::from_env();
    let text = fleet_store::hosts::text(&cfg).ok_or("fleet inventory could not be read")?;
    let rows = fleet_store::hosts::parse(&text, &cfg.group)?;
    let me = fleet_store::hosts::this_host();
    Ok(rows
        .iter()
        .filter_map(|r| r.at("name").as_str())
        .filter(|name| *name != me)
        .map(String::from)
        .collect())
}

fn launch(
    peers: &mut Peers,
    hosts: Vec<String>,
    runner: &str,
    deadline: Instant,
    start: f64,
    end: f64,
) {
    for host in hosts {
        let secs = deadline
            .saturating_duration_since(Instant::now())
            .as_secs()
            .max(1)
            .to_string();
        let mut command = Command::new("timeout");
        // The outer deadline also bounds a transport that never starts its remote timeout.
        command
            .args([
                &secs,
                "sh",
                "-c",
                &format!("exec {runner} \"$@\""),
                "burn-peer",
                &host,
                "timeout",
                &secs,
                "agent-usage",
                "burn",
                "--transcripts-json",
                "--since",
                &fleet_base::clock::utc_iso(start as i64),
                "--before",
                &fleet_base::clock::utc_iso(end as i64),
            ])
            .stdin(Stdio::null());
        peers.pending.push((
            host,
            std::thread::spawn(move || fleet_base::output(&mut command)),
        ));
    }
}

fn roster(output: std::io::Result<Output>) -> Result<Vec<String>, String> {
    let o = output.map_err(|e| format!("the peer list failed: {e}"))?;
    if o.status.code() == Some(124) {
        return Err(format!("the peer list did not finish in {PEER_BASE}s"));
    }
    if !o.status.success() {
        return Err(format!(
            "the peer list failed: {}",
            String::from_utf8_lossy(&o.stderr)
                .trim()
                .chars()
                .take(120)
                .collect::<String>()
        ));
    }
    Ok(String::from_utf8_lossy(&o.stdout)
        .split_whitespace()
        .filter(|h| {
            h.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        })
        .map(String::from)
        .collect())
}

impl Peers {
    pub fn finish(self, acc: &mut Value) {
        let mut read = Vec::new();
        let mut unread = self.unread;
        for (host, job) in self.pending {
            let result = job
                .join()
                .map_err(|_| "peer reader failed".to_string())
                .and_then(|r| r.map_err(|e| e.to_string()))
                .and_then(peer_shard)
                .and_then(|shard| merge(acc, &shard, &host));
            match result {
                Ok(()) => read.push(Value::Str(host)),
                Err(e) => unread.put(&host, Value::Str(e.chars().take(200).collect())),
            }
        }
        acc.put(
            "peers",
            Value::obj(vec![("read", Value::Arr(read)), ("unread", unread)]),
        );
    }
}

fn peer_shard(o: Output) -> Result<Value, String> {
    if o.status.code() == Some(124) {
        return Err("did not finish before the peer deadline".into());
    }
    if !o.status.success() {
        let why = String::from_utf8_lossy(&o.stderr)
            .trim()
            .replace('\n', " ")
            .chars()
            .take(160)
            .collect::<String>();
        return Err(format!(
            "rc {}: {}",
            o.status.code().unwrap_or(1),
            if why.is_empty() { "no stderr" } else { &why }
        ));
    }
    json::parse(&String::from_utf8_lossy(&o.stdout))
        .ok_or_else(|| "invalid transcript shard JSON".into())
}

fn fields(v: &Value) -> &[(String, Value)] {
    match v {
        Value::Obj(rows) => rows,
        _ => &[],
    }
}

fn require<'a>(v: &'a Value, key: &str) -> Result<&'a Value, String> {
    v.get(key).ok_or_else(|| format!("'{key}'"))
}

fn validate(shard: &Value) -> Result<(), String> {
    if shard.at("schema").f() != super::burn_scan::SCHEMA {
        return Err(format!(
            "shard schema {}, this burn reads {}",
            shard.at("schema").to_json(),
            super::burn_scan::SCHEMA
        ));
    }
    for key in COUNTERS {
        let v = require(shard, key)?;
        if !matches!(v, Value::Obj(_)) || fields(v).iter().any(|(_, row)| !numeric_object(row)) {
            return Err(format!("invalid {key} counters"));
        }
    }
    for key in SUMS {
        if require(shard, key)?.as_f64().is_none() {
            return Err(format!("invalid {key} sum"));
        }
    }
    for key in ["first_ctx", "tok"] {
        if !matches!(require(shard, key)?, Value::Arr(_)) {
            return Err(format!("invalid {key} list"));
        }
    }
    for key in [
        "every_kind",
        "first_parts",
        "every_parts",
        "meta",
        "kind_files",
        "h2c",
    ] {
        if !matches!(require(shard, key)?, Value::Obj(_)) {
            return Err(format!("invalid {key} object"));
        }
    }
    if !numeric_object(shard.at("every_kind")) || !numeric_array(shard.at("first_ctx")) {
        return Err("invalid request or first-context counts".into());
    }
    for key in ["first_parts", "every_parts"] {
        validate_parts(shard.at(key))?;
    }
    validate_transcripts(shard)?;
    Ok(())
}

fn validate_transcripts(shard: &Value) -> Result<(), String> {
    for row in shard.at("tok").items() {
        let v = row.items();
        if v.len() != 3
            || v[0].as_str().is_none()
            || v[1].as_str().is_none()
            || !numeric_object(&v[2])
        {
            return Err("invalid token row".into());
        }
    }
    for (_, paths) in fields(shard.at("kind_files")) {
        if !matches!(paths, Value::Arr(_)) || paths.items().iter().any(|p| p.as_str().is_none()) {
            return Err("invalid transcript paths".into());
        }
    }
    if fields(shard.at("meta"))
        .iter()
        .any(|(_, v)| v.items().len() != 3)
        || fields(shard.at("h2c"))
            .iter()
            .any(|(_, v)| v.items().len() != 5)
    {
        return Err("invalid transcript metadata".into());
    }
    Ok(())
}

fn numeric_object(v: &Value) -> bool {
    matches!(v, Value::Obj(_)) && fields(v).iter().all(|(_, n)| n.as_f64().is_some())
}

fn numeric_array(v: &Value) -> bool {
    matches!(v, Value::Arr(_)) && v.items().iter().all(|n| n.as_f64().is_some())
}

fn validate_parts(parts: &Value) -> Result<(), String> {
    for key in ["n", "ctx"] {
        if require(parts, key)?.as_f64().is_none() {
            return Err(format!("invalid request {key}"));
        }
    }
    for key in ["tool_chars", "tool_n"] {
        if !numeric_object(require(parts, key)?) {
            return Err(format!("invalid request {key}"));
        }
    }
    let rows = require(parts, "parts")?;
    if !matches!(rows, Value::Obj(_)) || fields(rows).iter().any(|(_, v)| !numeric_array(v)) {
        return Err("invalid request part samples".into());
    }
    Ok(())
}

fn sum_into(to: &mut Value, from: &Value) {
    for (key, value) in fields(from) {
        to.put(key, Value::Num(to.at(key).f() + value.f()));
    }
}

fn append(to: &mut Value, from: &Value) {
    if let Value::Arr(v) = to {
        v.extend_from_slice(from.items());
    }
}

/// A malformed shard or a duplicate machine leaves every local count unchanged.
pub fn merge(acc: &mut Value, shard: &Value, host: &str) -> Result<(), String> {
    let both = fields(shard.at("meta"))
        .iter()
        .filter(|(k, _)| acc.at("meta").get(k).is_some())
        .count();
    if both > 0 {
        return Err(format!("shares {both} sessions with this machine's transcripts (is FLEET_HOST this machine's roster name?)"));
    }
    validate(shard)?;
    for key in COUNTERS {
        let mut table = acc.at(key).clone();
        for (name, counters) in fields(shard.at(key)) {
            let mut row = table
                .get(name)
                .cloned()
                .unwrap_or_else(|| Value::Obj(Vec::new()));
            sum_into(&mut row, counters);
            table.put(name, row);
        }
        acc.put(key, table);
    }
    for key in SUMS {
        acc.put(key, Value::Num(acc.at(key).f() + shard.at(key).f()));
    }
    let mut first = acc.at("first_ctx").clone();
    append(&mut first, shard.at("first_ctx"));
    acc.put("first_ctx", first);
    let mut kinds = acc.at("every_kind").clone();
    sum_into(&mut kinds, shard.at("every_kind"));
    acc.put("every_kind", kinds);
    for key in ["first_parts", "every_parts"] {
        acc.put(key, merge_parts(acc.at(key), shard.at(key)));
    }
    for key in ["meta", "h2c"] {
        let mut table = acc.at(key).clone();
        for (name, value) in fields(shard.at(key)) {
            table.put(
                &if key == "h2c" {
                    format!("{host}:{name}")
                } else {
                    name.clone()
                },
                value.clone(),
            );
        }
        acc.put(key, table);
    }
    merge_paths(acc, shard, host);
    merge_tokens(acc, shard);
    Ok(())
}

fn merge_parts(a: &Value, b: &Value) -> Value {
    let mut out = a.clone();
    for key in ["n", "ctx"] {
        out.put(key, Value::Num(a.at(key).f() + b.at(key).f()));
    }
    for key in ["tool_chars", "tool_n"] {
        let mut counts = a.at(key).clone();
        sum_into(&mut counts, b.at(key));
        out.put(key, counts);
    }
    let mut parts = a.at("parts").clone();
    for (key, samples) in fields(b.at("parts")) {
        let mut values = parts
            .get(key)
            .cloned()
            .unwrap_or_else(|| Value::Arr(Vec::new()));
        append(&mut values, samples);
        parts.put(key, values);
    }
    out.put("parts", parts);
    out
}

fn merge_paths(acc: &mut Value, shard: &Value, host: &str) {
    let mut table = acc.at("kind_files").clone();
    for (kind, paths) in fields(shard.at("kind_files")) {
        let mut merged = table.at(kind).items().to_vec();
        merged.extend(
            paths
                .items()
                .iter()
                .map(|v| Value::Str(format!("{host}:{}", v.text()))),
        );
        merged.sort_by_key(Value::text);
        merged.dedup();
        table.put(kind, Value::Arr(merged));
    }
    acc.put("kind_files", table);
}

fn merge_tokens(acc: &mut Value, shard: &Value) {
    let mut rows = acc.at("tok").items().to_vec();
    for row in shard.at("tok").items() {
        let parts = row.items();
        if let Some(existing) = rows.iter_mut().find(|r| r.items()[..2] == parts[..2]) {
            if let Value::Arr(v) = existing {
                sum_into(&mut v[2], &parts[2]);
            }
        } else {
            rows.push(row.clone());
        }
    }
    acc.put("tok", Value::Arr(rows));
}

pub fn line(peers: &Value) -> String {
    let read = peers
        .at("read")
        .items()
        .iter()
        .map(Value::text)
        .collect::<Vec<_>>()
        .join(", ");
    let mut unread = fields(peers.at("unread")).to_vec();
    unread.sort_by(|a, b| a.0.cmp(&b.0));
    let why = unread
        .iter()
        .map(|(h, e)| format!("{h}: {}", e.text()))
        .collect::<Vec<_>>()
        .join("; ");
    format!(
        "peers read: {}{}",
        if read.is_empty() { "none" } else { &read },
        if why.is_empty() {
            String::new()
        } else {
            format!("  (unread, their sessions count by bill only: {why})")
        }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty() -> Value {
        let mut v = Value::obj(vec![(
            "schema",
            Value::Num(super::super::burn_scan::SCHEMA),
        )]);
        for key in COUNTERS
            .iter()
            .copied()
            .chain(["every_kind", "meta", "kind_files", "h2c"])
        {
            v.put(key, Value::Obj(Vec::new()));
        }
        for key in SUMS {
            v.put(key, Value::Num(0.0));
        }
        for key in ["first_ctx", "tok"] {
            v.put(key, Value::Arr(Vec::new()));
        }
        for key in ["first_parts", "every_parts"] {
            v.put(key, super::super::requests::Parts::default().json());
        }
        v
    }

    #[test]
    fn a_partial_peer_is_rejected_without_adding_its_first_counter() {
        let mut acc = empty();
        let before = acc.clone();
        let bad = json::parse(r#"{"schema":3,"meta":{},"kind":{"main":{"input":999}}}"#).unwrap();
        assert_eq!(merge(&mut acc, &bad, "bad"), Err("'model'".into()));
        assert_eq!(acc, before);
        // a peer on schema 2 ships each h2c row's first prompt, not its fleet flag, so it is refused whole
        let mut old = empty();
        old.put("schema", Value::Num(2.0));
        assert_eq!(
            merge(&mut acc, &old, "old"),
            Err("shard schema 2, this burn reads 3".into())
        );
    }

    #[test]
    fn paths_gain_host_but_a_shared_session_refuses_the_entire_shard() {
        let mut acc = empty();
        let mut peer = empty();
        peer.put(
            "meta",
            json::parse(r#"{"s1":["interactive","/work",1]}"#).unwrap(),
        );
        peer.put(
            "kind_files",
            json::parse(r#"{"interactive":["/work/s1.jsonl"]}"#).unwrap(),
        );
        peer.put("wait_calls", Value::Num(2.0));
        merge(&mut acc, &peer, "worker").unwrap();
        assert_eq!(
            acc.at("kind_files").at("interactive").items()[0].text(),
            "worker:/work/s1.jsonl"
        );
        assert_eq!(acc.at("wait_calls").f(), 2.0);
        let before = acc.clone();
        assert!(merge(&mut acc, &peer, "same")
            .unwrap_err()
            .starts_with("shares 1 sessions"));
        assert_eq!(acc, before);
    }
}
