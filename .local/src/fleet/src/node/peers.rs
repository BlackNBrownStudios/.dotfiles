//! What every machine published to `lease-ready/<host>`: `publish` writes this machine's record, `peers`
//! reads them all as the others see them.

use super::needs::{
    board_needs, lease_homes, lease_needs, oom_kills, tools_needs, BOARD_MARK, OOM_NEED,
};
use super::{cpu, ok, Ctx};
use crate::json::Value;
use std::path::{Path, PathBuf};

const USAGE_PEERS: &str = "usage: fleet-node peers [--names] [--tools] | peers --homes";

fn sync_dir() -> PathBuf {
    agent_core::store::root().join(".sync")
}

fn no_lease() -> PathBuf {
    sync_dir().join("no-lease")
}

/// A peer that cannot read the board writes the no-lease marker, so it never takes even a lapsed lease, and
/// removes it once the board reads again. A marker it did not write (home-config's fleet-worker play, the
/// drill) is left alone. The holder writes none: a marker would stop its renew, and a fleet left with no
/// holder has no Sentinel to say so.
fn mark_board(c: &Ctx, line: &str) {
    let f = no_lease();
    if line.is_empty() {
        let mine = std::fs::read_to_string(&f).is_ok_and(|t| t.lines().next() == Some(BOARD_MARK));
        if mine {
            let _ = std::fs::remove_file(&f);
        }
    } else if !line.starts_with("notes took") && !f.exists() && !ok(&[&c.lease, "held"], 0) {
        let _ = std::fs::write(&f, format!("{BOARD_MARK}\n{line}\n"));
    }
}

fn lines_value(v: &[String]) -> Value {
    Value::Arr(v.iter().map(|s| Value::Str(s.clone())).collect())
}

/// A record as `publish` compares it: the same but for `at`, and each lease's peak read as whole cores busy,
/// so a peak that moves by seconds rewrites nothing before the refresh.
fn same_key(v: &Value) -> String {
    let Value::Obj(kv) = v else {
        return String::new();
    };
    let mut out: Vec<(String, Value)> = Vec::new();
    for (k, x) in kv {
        match k.as_str() {
            "at" => {}
            "lease_cpu" => {
                let mut leases: Vec<(String, Value)> = x
                    .entries()
                    .iter()
                    .map(|(l, c)| {
                        (
                            l.clone(),
                            Value::Num((c.at("peak_cpu_s").as_f64().unwrap_or(0.0) / 900.0).ceil()),
                        )
                    })
                    .collect();
                leases.sort_by(|a, b| a.0.cmp(&b.0));
                out.push((k.clone(), Value::Obj(leases)));
            }
            _ => out.push((k.clone(), x.clone())),
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Value::Obj(out).to_json()
}

/// Each lease's busiest 15 minutes here, which holder_need reads from every machine (fleet-node size).
fn lease_cpus(c: &Ctx) -> Vec<(String, Value)> {
    let mut leases = Vec::new();
    for lease in crate::var_or("FLEET_LEASE_NAMES", "fleet tools").split_whitespace() {
        if let Ok(m) = cpu::lease_cpu(c, lease) {
            leases.push((
                lease.to_string(),
                Value::obj(vec![
                    ("peak_cpu_s", Value::Num(m.peak as f64)),
                    ("peak_at", Value::Num(m.at as f64)),
                    ("window_cpu_s", Value::Num(m.total as f64)),
                ]),
            ));
        }
    }
    leases
}

/// The cores the agent units get, 0 (said once) when they cannot be read.
fn published_cores() -> u64 {
    match cpu::home_cores() {
        Ok(n) => n,
        Err(rc) => {
            if rc == 2 {
                eprintln!(
                    "fleet-node: {}, so cores is published as 0",
                    cpu::HOME_CORES_UNKNOWN
                );
            }
            0
        }
    }
}

/// True when the last record at `f` says the same as `rec` and is younger than FLEET_READY_REFRESH_S.
fn unchanged(f: &Path, rec: &Value, now: i64) -> bool {
    let refresh =
        super::digits(&crate::var_or("FLEET_READY_REFRESH_S", "1800")).unwrap_or(1800) as f64;
    let last = std::fs::read_to_string(f)
        .ok()
        .and_then(|t| crate::json::parse(&t));
    last.is_some_and(|last| {
        let age = now as f64 - last.at("at").as_f64().unwrap_or(0.0);
        same_key(&last) == same_key(rec) && age < refresh
    })
}

/// This machine's record in `lease-ready/<host>`: whether it may hold the lease (no no-lease marker) and what
/// `ready` found lacking. Written whole, and only when it differs from the last or the last is
/// FLEET_READY_REFRESH_S old.
pub(crate) fn publish(c: &Ctx) -> i32 {
    let host = &c.me;
    let name_ok = host.starts_with(|ch: char| ch.is_ascii_alphanumeric())
        && host
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-'));
    if !name_ok {
        eprintln!("fleet-node: this machine's name {host} cannot name a record");
        return 2;
    }
    let sync = sync_dir();
    if !sync.is_dir() {
        eprintln!(
            "fleet-node: there is no {}, so this is no store peer and nothing was published",
            sync.display()
        );
        return 2;
    }
    let dir = match agent_core::store_write_dir!("lease-ready") {
        Ok(d) => d,
        Err(e) => {
            eprintln!("fleet-node: {e}");
            return 2;
        }
    };
    let board = board_needs(c);
    mark_board(c, &board);
    // fleet-lease renew takes the lease only on a joined clone (.sync/peer) with no no-lease marker.
    let cand = sync.join("peer").is_file() && !no_lease().exists();
    let needs = lease_needs(c, Some(&board));
    let tneeds = tools_needs(c);
    // oom_at: the newest kill the OOM need counts, so peers can tell one a fix watermark already answered (live_needs).
    let oom_at = oom_kills().ok().flatten().map_or(0, |(_, t)| t);
    // lease_cpu: each lease's busiest 15 minutes here, which holder_need reads from every machine (fleet-node size).
    let leases = lease_cpus(c);
    let cores = published_cores();
    let now = crate::clock::now();
    let rec = Value::obj(vec![
        ("host", Value::Str(host.clone())),
        ("at", Value::Num(now as f64)),
        ("candidate", Value::Bool(cand)),
        ("ready", Value::Bool(needs.is_empty())),
        ("needs", lines_value(&needs)),
        ("oom_at", Value::Num(oom_at as f64)),
        ("tools_ready", Value::Bool(tneeds.is_empty())),
        ("tools_needs", lines_value(&tneeds)),
        ("cores", Value::Num(cores as f64)),
        ("lease_cpu", Value::Obj(leases)),
    ]);
    let f = dir.join(host);
    if unchanged(&f, &rec, now) {
        return 0;
    }
    let _ = std::fs::create_dir_all(&dir);
    let tmp = dir.join(format!(".{host}.tmp"));
    if std::fs::write(&tmp, format!("{}\n", rec.to_json()))
        .and_then(|()| std::fs::rename(&tmp, &f))
        .is_err()
    {
        eprintln!("fleet-node: cannot write {}", f.display());
        return 1;
    }
    if !ok(&["store-sync", "--now", "--bg"], 0) {
        eprintln!("fleet-node: store-sync did not start, so {} reaches the other machines on its next sync", f.display());
    }
    0
}

/// SENTINEL_SINCE when it is an epoch, else 0 (no watermark: every need counts).
fn fix_since() -> i64 {
    super::digits(&crate::var("SENTINEL_SINCE")).map_or(0, |v| v as i64)
}

/// A record's needs without its OOM need when every kill it counts (oom_at, its newest) is at or before
/// `since`, the watch's fix watermark (SENTINEL_SINCE): a kill the fix answered stays in the record's
/// FLEET_READY_OOM_WINDOW_S, so without this a fixed slice reads red until the window rolls past and
/// `watch-companion-loop resolve` cannot clear it (ar-10035). A kill after the fix still counts. Every other
/// need, and `ready` itself, stand.
fn live_needs(r: &Value, since: i64) -> Vec<String> {
    let at = r.at("oom_at").as_f64().unwrap_or(0.0);
    let needs = r.at("needs").items().iter().map(Value::text);
    if since > 0 && at > 0.0 && at <= since as f64 {
        needs.filter(|n| !n.starts_with(OOM_NEED)).collect()
    } else {
        needs.collect()
    }
}

/// Every record file, name and parse, as the shell glob listed them (no dotfiles).
fn files() -> Option<Vec<(String, Option<Value>)>> {
    let dir = agent_core::store::dir("lease-ready").ok()?;
    let mut v: Vec<(String, Option<Value>)> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| !e.file_name().to_string_lossy().starts_with('.') && e.path().is_file())
                .map(|e| {
                    let parsed = std::fs::read_to_string(e.path())
                        .ok()
                        .and_then(|t| crate::json::parse(&t));
                    (
                        e.file_name().to_string_lossy().into_owned(),
                        parsed.filter(|p| matches!(p, Value::Obj(_))),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    Some(v)
}

struct Peers {
    /// "<line>" per record, then the summary the caller prints.
    lines: Vec<String>,
    names: Vec<String>,
    ready: usize,
    total: usize,
}

fn first_or(v: &[String], none: &str) -> String {
    v.first().cloned().unwrap_or_else(|| none.to_string())
}

fn read_peers(tools: bool) -> Option<Peers> {
    let files = files()?;
    let (now, since) = (crate::clock::now(), fix_since());
    let mut p = Peers {
        lines: Vec::new(),
        names: Vec::new(),
        ready: 0,
        total: files.len(),
    };
    for (file, rec) in files {
        let (host, yes, line) = match rec {
            None => (
                file.clone(),
                false,
                format!("{file}: its record does not parse"),
            ),
            Some(r) => {
                let h = r
                    .at("host")
                    .as_str()
                    .map_or_else(|| "?".to_string(), String::from);
                let age = (now as f64 - r.at("at").as_f64().unwrap_or(0.0)).max(0.0);
                let needs = live_needs(&r, since);
                let unready = !r.at("ready").truthy()
                    && (r.at("needs").items().is_empty() || !needs.is_empty());
                // measured: three refreshes (FLEET_READY_REFRESH_S 1800) of silence is a peer that stopped publishing
                if age > 5400.0 {
                    (
                        h.clone(),
                        false,
                        format!(
                            "{h}: no report for {} minutes, so it is not counted",
                            (age / 60.0).floor()
                        ),
                    )
                } else if !r.at("candidate").truthy() {
                    (
                        h.clone(),
                        false,
                        format!("{h}: never holds the lease (its no-lease marker)"),
                    )
                } else if unready {
                    let more = if needs.len() > 1 {
                        format!(" (+{} more)", needs.len() - 1)
                    } else {
                        String::new()
                    };
                    (
                        h.clone(),
                        false,
                        format!(
                            "{h}: not ready: {}{more}",
                            first_or(&needs, "no reason given")
                        ),
                    )
                } else if tools && !r.at("tools_ready").truthy() {
                    let tn: Vec<String> = r
                        .at("tools_needs")
                        .items()
                        .iter()
                        .map(Value::text)
                        .collect();
                    (
                        h.clone(),
                        false,
                        format!(
                            "{h}: lease-ready, not tools-ready: {}",
                            first_or(&tn, "no reason given")
                        ),
                    )
                } else if tools {
                    (h.clone(), true, format!("{h}: lease-ready and tools-ready"))
                } else {
                    (h.clone(), true, format!("{h}: lease-ready"))
                }
            }
        };
        if yes {
            p.ready += 1;
            p.names.push(host);
        }
        p.lines.push(line);
    }
    Some(p)
}

/// Each published record read as the others see it; rc 1 under FLEET_LEASE_MIN_READY, or with --tools when no
/// machine is lease-ready and tools-ready.
fn peers(args: &[String]) -> i32 {
    let names_only = args.iter().any(|a| a == "--names");
    let tools = args.iter().any(|a| a == "--tools");
    let min = if tools {
        1
    } else {
        super::digits(&crate::var_or("FLEET_LEASE_MIN_READY", "2")).unwrap_or(2) as usize
    };
    let Some(p) = read_peers(tools) else {
        eprintln!("fleet-node: the lease-ready store is not registered");
        return 2;
    };
    if names_only {
        for n in &p.names {
            println!("{n}");
        }
    } else {
        for l in &p.lines {
            println!("{l}");
        }
        if tools {
            println!(
                "{} tools-ready of {} peers (the tools lease needs at least 1)",
                p.ready, p.total
            );
        } else {
            if p.total == 0 {
                println!("no machine has published lease readiness (fleet-node publish)");
            }
            println!(
                "{} lease-ready of {} peers (the fleet keeps at least {min})",
                p.ready, p.total
            );
        }
    }
    i32::from(p.ready < min)
}

/// peers' line for each lease home (fleet-lease homes), every need of one that is not ready after it; rc 1
/// when any home is not lease-ready or never published. A record's own needs, less an OOM need the fix
/// watermark answered (live_needs), so this reads the same from any machine. Each home's line is a stage
/// line, `OK  ` for a lease-ready home and `RED ` for any other: fleet-bench triage keys a watch's cause on
/// its first RED line (watch_red_sig), so faults on different homes are different causes. Unprefixed, every
/// trip on any home was one cause, and three unrelated faults on three homes, each fixed, read as one red
/// coming back and asked the human (ar-10035, ar-10222).
fn peers_homes(c: &Ctx) -> i32 {
    let Some(p) = read_peers(false) else {
        eprintln!("fleet-node: the lease-ready store is not registered");
        return 2;
    };
    let since = fix_since();
    let homes = lease_homes(c);
    if homes.is_empty() {
        println!("fleet-lease names no lease homes");
        return 1;
    }
    let mut bad = false;
    for h in homes {
        let own = format!("{h}: ");
        let line = p
            .lines
            .iter()
            .find(|l| l.starts_with(&own))
            .cloned()
            .unwrap_or_else(|| {
                format!("{h}: has published no lease readiness (fleet-node publish there)")
            });
        if line == format!("{h}: lease-ready") {
            println!("OK  {line}");
            continue;
        }
        println!("RED {line}");
        bad = true;
        // Only a "not ready:" line already shows needs[0]; a stale or no-lease line shows none.
        let from = usize::from(line.starts_with(&format!("{h}: not ready: ")));
        if let Some(r) = cpu::record(&h) {
            for n in live_needs(&r, since).iter().skip(from) {
                println!("  {n}");
            }
        }
    }
    i32::from(bad)
}

/// The `peers` verb's arguments.
pub(crate) fn peers_verb(c: &Ctx, rest: &[String]) -> i32 {
    if rest.first().is_some_and(|a| a == "--homes") {
        if rest.len() != 1 {
            eprintln!("usage: fleet-node peers --homes");
            return 2;
        }
        return peers_homes(c);
    }
    if rest.iter().any(|a| a != "--names" && a != "--tools") {
        eprintln!("{USAGE_PEERS}");
        return 2;
    }
    peers(rest)
}
