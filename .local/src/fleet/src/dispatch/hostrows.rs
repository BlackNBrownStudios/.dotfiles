//! The machines as `hosts --json` and the hosts snapshot carry them: one row each, from the last
//! probe's table (place.rs), plus the queue items whose session never got past its start there.
//! hosts.rs reads these rows back; its holder-row op makes the figures laid over this machine's own.
//!
//! Its `fleet-dispatch store` ops, each with the machine table on stdin (place_store in hosts.sh
//! writes it, with `var queue`, `var own` and `var fails` for host-rows):
//! host-rows    a JSON row a machine: each worker, then this one while it holds the fleet lease

use super::op::Ops;
use super::place::Table;
use crate::ask::sys::{run, Opt};
use crate::dispatch_constants::DISPATCH_REAP_GRACE;
use crate::triage_files;
use fleet_base::call::emit;
use fleet_base::clock;
use fleet_base::json::{self, Value};
use fleet_store::hosts::{self, lease_held, SSH_LOST};
use std::collections::BTreeSet;

/// Where main's transcripts are, under HOME. `claude-acct link` shares it into every account, so a
/// session moved between accounts is still found there.
const MAIN_PROJECTS: &str = ".claude/projects";

fn texts<'a>(it: impl Iterator<Item = &'a str>) -> Value {
    let kept = it.filter(|s| !s.is_empty());
    Value::Arr(kept.map(|s| Value::Str(s.into())).collect())
}

fn number(s: Option<&str>) -> Value {
    s.and_then(json::tonumber).unwrap_or(Value::Null)
}

/// The queue items that hold a machine's slot: every active item, one JSON value each.
fn queue(t: &Table) -> Vec<Value> {
    json::values(t.var("queue"))
}

/// The session ids of each of a worker's Claude items that started over the reap grace ago. One
/// that records no start counts as past it, and one whose start does not read is left out.
fn past_start(items: &[Value], host: &str, now: i64, grace: i64) -> Vec<Vec<String>> {
    let past = |it: &&Value| match it.str_at("started") {
        "" => true,
        at => clock::epoch_of(at).is_some_and(|t| now - t >= grace),
    };
    items
        .iter()
        .filter(|it| it.str_at("host") == host && it.str_at("state") != "queued")
        .filter(|it| matches!(it.str_at("agent"), "" | "claude"))
        .filter(|it| !it.str_at("sessions").is_empty())
        .filter(past)
        .map(|it| {
            let ids = it.str_at("sessions");
            ids.split_whitespace().map(String::from).collect()
        })
        .collect()
}

/// How many of those items have no transcript on the worker for any session they record. Claude
/// writes `<id>.jsonl` on its first turn, so one with none never got past its start: on 2026-11-18,
/// 27 sat on razer-laptop's first-run screen and nothing paged. agent-panel is no witness: it does
/// not check that a transcript exists. None when the worker does not answer.
fn stuck(items: &[Vec<String>], find: impl Fn(&[String]) -> Option<String>) -> Option<usize> {
    if items.is_empty() {
        return Some(0);
    }
    let names: Vec<String> = items
        .iter()
        .flatten()
        .map(|s| s.clone() + ".jsonl")
        .collect();
    let found = find(&names)?;
    let has: BTreeSet<&str> = found.lines().collect();
    let none = |ids: &&Vec<String>| {
        !ids.iter()
            .any(|s| has.contains(format!("{s}.jsonl").as_str()))
    };
    Some(items.iter().filter(none).count())
}

/// The transcripts of those names on the worker: one find over main's projects dir and every
/// account's own, for one not linked yet. -H follows a start point that is that shared link.
fn transcripts(host: &str, names: &[String]) -> Option<String> {
    let home = agent_core::paths::home_or_empty_string() + "/";
    let own = agent_core::account::load().into_iter().map(|a| a.dir);
    let own = own.filter(|d| !d.is_empty());
    let dirs: BTreeSet<String> = own
        .map(|d| format!("{}/projects", d.strip_prefix(&home).unwrap_or(&d)))
        .chain([MAIN_PROJECTS.to_string()])
        .collect();
    let ssh = hosts::host_run();
    let mut words = vec![ssh.as_str(), host, "find", "-H"];
    words.extend(dirs.iter().map(String::as_str));
    words.extend(["-maxdepth", "2", "("]);
    for (i, n) in names.iter().enumerate() {
        words.extend(if i == 0 { &[][..] } else { &["-o"][..] });
        words.extend(["-name", n]);
    }
    words.extend([")", "-printf", "%f\\n"]);
    // A dir missing there is find's exit 1, not an answer missing.
    let r = run(&words, &Opt::quiet());
    (r.code != SSH_LOST).then_some(r.out)
}

/// The alerts firing with that machine as their label: the evidence of the alertmanager watch lists
/// one `<alert> <label>` line for each while the watch reads TRIP. Nothing while it reads OK, whose
/// file may still hold the last trip's lines, or when it is unread. The watch is triage's
/// (TRIAGE_ALERT_WATCH): the bash entry's ALERTS_WATCH went with it (P239c), and an unset copy read
/// no watch at all (P239d).
pub(crate) fn alerts(name: &str) -> Vec<String> {
    let setting = |k: &str| triage_files::setting(k, &fleet_base::env_set);
    let (Ok(dir), Ok(watch)) = (setting("TRIAGE_WATCH_STATE"), setting("TRIAGE_ALERT_WATCH"))
    else {
        return vec![];
    };
    let read = |ext: &str| std::fs::read_to_string(format!("{dir}/{watch}.{ext}"));
    match read("state") {
        Ok(s) if s.trim_end() == "TRIP" => firing(&read("out").unwrap_or_default(), name),
        _ => vec![],
    }
}

fn firing(out: &str, name: &str) -> Vec<String> {
    let mine: BTreeSet<&str> = out
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>())
        .filter(|w| w.get(1) == Some(&name))
        .map(|w| w[0])
        .filter(|a| {
            a.starts_with(|c: char| c.is_ascii_alphabetic())
                && a.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
        .collect();
    mine.into_iter().map(String::from).collect()
}

/// A probed machine's measured size: the sessions it held at the probe plus the ones its room took
/// then, so this pass's starts there move its free, not its size. None for one that did not report
/// its memory.
fn size(t: &Table, name: &str) -> Option<i64> {
    let held: i64 = t.room_word(name, 3).parse().ok()?;
    Some(held + t.room_word(name, 0).parse().unwrap_or(0))
}

pub(super) fn sizes(t: &Table) -> Value {
    let one = |h: &str| Some((h.to_string(), Value::Num(size(t, h)? as f64)));
    Value::Obj(t.workers().filter_map(one).collect())
}

/// One machine's row. `stuck` is null with no queue read, never a guessed 0; `free` is null for a
/// machine no probe read.
fn row(t: &Table, inv: &Value, stuck: Value, alerts: &[String], fails: &Value) -> Value {
    let name = inv.str_at("name");
    let get = |map: &str| t.get(map, name).unwrap_or("");
    let probe = get("probe");
    let field = |i: usize| number(probe.split(' ').nth(i));
    let count = |n: Option<i64>| n.map_or(Value::Null, |n| Value::Num(n as f64));
    let or_none = |k: &str| inv.or(k, &Value::Arr(vec![])).clone();
    let (cpu, mem) = t.booking(name);
    let why = t.why(name, 1).unwrap_or_default();
    Value::obj(vec![
        ("name", inv.at("name").clone()),
        ("dest", inv.at("dest").clone()),
        ("place", inv.at("place").clone()),
        ("max_live", count(size(t, name))),
        ("free", count(t.get("room", name).map(|_| t.free(name)))),
        ("room_why", Value::Str(t.room_why(name).into())),
        ("stuck", stuck),
        ("probe", Value::Str(probe.into())),
        ("kit", texts(get("kit").split(' '))),
        ("why", Value::Str(why)),
        ("repos", inv.at("repos").clone()),
        ("agent_cores", count(t.agent_cores(name))),
        (
            "booked",
            Value::obj(vec![("cpu", cpu), ("mem_kb", Value::Num(mem))]),
        ),
        ("booked_why", Value::Str(t.booked_why().unwrap_or_default())),
        ("harnesses", or_none("harnesses")),
        ("harness_ready", texts(get("harn").split(' '))),
        ("harness_why", Value::Str(get("harn_why").into())),
        ("missing", texts(get("missing").split('\n'))),
        ("boot", field(7)),
        ("probed", field(8)),
        ("alerts", texts(alerts.iter().map(String::as_str))),
        ("fails", fails.at(name).clone()),
    ])
}

/// Every machine's row: each worker in the inventory's order, then this machine, marked `holder`,
/// while it holds the fleet lease and the inventory lists it. Off the lease this machine is another
/// holder's worker. `own` is its pass's figures (hosts.rs holder_row), laid over the probe's, or
/// null when they did not build.
fn rows(
    t: &Table,
    holds: bool,
    stuck: impl Fn(&str) -> Value,
    alerts: impl Fn(&str) -> Vec<String>,
) -> Vec<Value> {
    let read = |k: &str| json::parse(t.var(k).trim()).unwrap_or(Value::Null);
    let (own, fails) = (read("own"), read("fails"));
    let others = t.roster.iter().filter(|r| r.str_at("name") != t.me);
    let mut out: Vec<Value> = others
        .map(|r| {
            let name = r.str_at("name");
            row(t, r, stuck(name), &alerts(name), &fails)
        })
        .collect();
    if let Some(me) = t.row(&t.me).filter(|_| holds) {
        let mut mine = row(t, me, Value::Null, &alerts(&t.me), &fails);
        mine.put("holder", Value::Bool(true));
        for (k, v) in own.entries() {
            mine.put(k, v.clone());
        }
        out.push(mine);
    }
    out
}

pub(crate) const OPS: &Ops = &[("host-rows", &[], 0, |c| {
    let t = Table::load(c)?;
    let (items, now) = (queue(&t), clock::now());
    let count = |name: &str| {
        if t.var("queue").trim().is_empty() {
            return Value::Null;
        }
        let past = past_start(&items, name, now, DISPATCH_REAP_GRACE);
        stuck(&past, |names| transcripts(name, names)).map_or(Value::Null, json::count)
    };
    let holds = lease_held();
    for r in rows(&t, holds, count, alerts) {
        emit(r.to_json());
    }
    Ok(0)
})];

#[cfg(test)]
mod tests {
    use super::super::place::tests::table;
    use super::*;

    fn all(t: &Table, holds: bool) -> Vec<Value> {
        rows(t, holds, |_| Value::Null, |_| vec![])
    }

    #[test]
    fn a_row_is_the_probe_s_figures_and_an_unread_one_is_null() {
        let mut t = table();
        t.set("taken", "w1", "1");
        t.set("missing", "w1", "/r/app\n");
        t.set("harn", "w1", "codex");
        t.set("var", "booked", r#"{"w1":{"cpu":1.5,"mem":2097152}}"#);
        t.set("var", "fails", r#"{"w1":{"failed":1,"total":2}}"#);
        t.roster[1].put("harnesses", json::parse(r#"["codex"]"#).unwrap());
        let got = all(&t, false);
        assert_eq!(got.len(), 2);
        assert_eq!(
            got[0].to_json(),
            r#"{"name":"w1","dest":"w1.lan","place":true,"max_live":6,"free":3,"room_why":"8.0 GiB available: 4 sessions","stuck":null,"probe":"2.0 24 1 60 0 1 55.0 1 2","kit":["claude","codex","srt","ghwf"],"why":"","repos":["/r/dot","/r/app"],"agent_cores":16,"booked":{"cpu":1.5,"mem_kb":2048},"booked_why":"","harnesses":["codex"],"harness_ready":["codex"],"harness_why":"","missing":["/r/app"],"boot":1,"probed":2,"alerts":[],"fails":{"failed":1,"total":2}}"#
        );
        t.maps.get_mut("probe").unwrap().remove("w2");
        t.maps.get_mut("room").unwrap().remove("w2");
        let w2 = &all(&t, false)[1];
        for k in ["max_live", "free", "boot", "probed", "fails", "agent_cores"] {
            assert_eq!(*w2.at(k), Value::Null, "{k}");
        }
        assert!(w2.str_at("why").contains("is not placed"));
    }

    #[test]
    fn the_holder_s_row_is_last_with_its_pass_s_figures_over_the_probe_s() {
        let mut t = table();
        t.set(
            "var",
            "own",
            r#"{"holder":true,"max_live":null,"free":0,"why":"run units full","note":1}"#,
        );
        let got = all(&t, true);
        let me = &got[2];
        assert_eq!(
            (me.str_at("name"), me.str_at("why")),
            ("here", "run units full")
        );
        assert_eq!(*me.at("max_live"), Value::Null);
        assert_eq!(me.at("free").as_f64(), Some(0.0));
        // Figures that did not build leave the probe's.
        t.set("var", "own", "");
        let me = &all(&t, true)[2];
        assert_eq!(me.at("free").as_f64(), Some(3.0));
        assert!(me.at("holder").truthy());
        // NEGATIVE CONTROL: the inventory may not list it.
        t.roster.remove(0);
        assert_eq!(all(&t, true).len(), 2);
    }

    #[test]
    fn sizes_are_the_workers_that_reported_their_memory() {
        let mut t = table();
        assert_eq!(sizes(&t).to_json(), r#"{"w1":6,"w2":6}"#);
        t.set("room", "w2", "0 0 0 - ");
        assert_eq!(sizes(&t).to_json(), r#"{"w1":6}"#);
    }

    #[test]
    fn a_stuck_start_is_a_claude_item_with_no_transcript_past_the_grace() {
        let q = json::values(
            r#"{"host":"w1","state":"running","sessions":"a b","started":"1970-01-01T00:00:00Z"}
{"host":"w1","state":"running","sessions":"c","agent":"claude"}
{"host":"w1","state":"running","sessions":"d","started":"1970-01-01T00:15:00Z"}
{"host":"w1","state":"running","sessions":"e","started":"soon"}
{"host":"w1","state":"running","sessions":"f","agent":"codex"}
{"host":"w1","state":"queued","sessions":"g"}
{"host":"w1","state":"running"}
{"host":"w2","state":"running","sessions":"h"}"#,
        );
        let past = past_start(&q, "w1", 1000, 600);
        assert_eq!(past, [vec!["a".to_string(), "b".into()], vec!["c".into()]]);
        assert_eq!(stuck(&past, |_| Some("b.jsonl\n".into())), Some(1));
        assert_eq!(stuck(&past, |_| Some(String::new())), Some(2));
        // No answer is no count, and with no such item the worker is not asked.
        assert_eq!(stuck(&past, |_| None), None);
        assert_eq!(stuck(&[], |_| panic!("asked")), Some(0));
    }

    #[test]
    fn a_machine_s_alerts_are_the_named_lines_with_its_label() {
        let out = "HostDown w1\nHostDown w1 now\nDiskFull w2\n3 w1\nA-b w1\nCpuHot w1\n";
        assert_eq!(firing(out, "w1"), ["CpuHot", "HostDown"]);
        assert!(firing(out, "w3").is_empty());
    }

    #[test]
    fn the_alerts_are_read_from_triages_alert_watch_while_it_trips() {
        let d = std::env::temp_dir().join(format!("hostrows-alerts-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("alertmanager-fleet.state"), "TRIP\n").unwrap();
        std::fs::write(
            d.join("alertmanager-fleet.out"),
            "HostDown w1\nDiskFull w2\n",
        )
        .unwrap();
        let s = fleet_base::test_util::calls::Script::new();
        s.env("TRIAGE_WATCH_STATE", &d.display().to_string());
        assert_eq!(alerts("w1"), ["HostDown"]);
        // NEGATIVE CONTROL: a watch that reads OK fires nothing, whatever its last evidence holds.
        std::fs::write(d.join("alertmanager-fleet.state"), "OK\n").unwrap();
        assert!(alerts("w1").is_empty());
        drop(s);
        let _ = std::fs::remove_dir_all(&d);
    }
}
