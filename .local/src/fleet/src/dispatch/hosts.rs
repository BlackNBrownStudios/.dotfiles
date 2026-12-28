//! The fleet's machines as `fleet-dispatch hosts` shows them and the hosts snapshot carries them:
//! each `host_rows` line as the line a human reads, and each machine's session failure rate.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! hosts-text                             host_rows' JSON lines -> one line a machine (hosts.sh)
//! host-fails --days N [--me H]   `agent-queue list --json --state done` -> each worker's failure rate, and the lease holder's since its tenure began; `{}` for a list that does not read (hosts.sh)
//! holder-row --name N --machine W --open 1|'' --read E --boot E --fails F < headroom   the lease holder's snapshot figures (hosts.sh)

use super::op::{int, item, Ops};
use crate::ask::sys::{run, Opt};
use crate::call::{emit, need, Call};
use crate::clock;
use crate::json::{self, Value};
use std::cmp::Ordering;

/// `hosts-text`: one tab-separated line a machine from host_rows' JSON lines (`hosts --json`): its
/// name, ssh dest, placement (or that it holds the lease), free over size, then why it takes none (or `open`), and its stuck
/// starts, kit, harnesses, missing checkouts and k3s bookings when it has any.
pub fn hosts_text(rows: &[Value]) -> String {
    rows.iter().map(|r| host_line(r) + "\n").collect()
}

fn host_line(r: &Value) -> String {
    let empty = Value::Str(String::new());
    let zero = Value::Num(0.0);
    let list = |k: &str| -> Option<String> {
        let v = r.at(k).items();
        (!v.is_empty()).then(|| v.iter().map(json::join_cell).collect::<Vec<_>>().join(", "))
    };
    let mut s = format!(
        "{}\t{}\t{}\t{}/{} free\t",
        r.at("name").text(),
        json::or_dash(r.at("dest")),
        if r.at("holder").truthy() {
            "holds the lease"
        } else if r.at("place").truthy() {
            "placed"
        } else {
            "not placed"
        },
        json::or_dash(r.at("free")),
        json::or_dash(r.at("max_live")),
    );
    let room_why = r.or("room_why", &empty);
    if *r.at("why") != empty {
        s += &r.at("why").text();
    } else if *room_why == empty {
        s += "open";
    } else {
        s += &format!("open; {}", room_why.text());
    }
    if json::cmp(r.or("stuck", &zero), &zero) == Ordering::Greater {
        s += &format!(
            "; {} stuck at start (no transcript past the reap grace)",
            r.at("stuck").text()
        );
    }
    if let Some(k) = list("kit") {
        s += &format!("; has {k}");
    }
    if let Some(h) = list("harness_ready") {
        s += &format!("; runs {h}");
    }
    if *r.or("harness_why", &empty) != empty {
        s += &format!("; cannot run {}", r.at("harness_why").text());
    }
    if let Some(m) = list("missing") {
        s += &format!("; no checkout of {m}");
    }
    s + &booked_note(r)
}

/// What k3s books on a worker: why its room is the whole-machine check, else the cores and GiB its
/// pods book, else nothing.
fn booked_note(r: &Value) -> String {
    let empty = Value::Str(String::new());
    let zero = Value::Num(0.0);
    let booked = r.at("booked");
    let (cpu, mem) = (booked.or("cpu", &zero), booked.or("mem_kb", &zero));
    if *r.or("booked_why", &empty) != empty {
        format!(
            "; {}, so its room is the whole-machine check",
            r.at("booked_why").text()
        )
    } else if json::cmp(cpu, &zero) == Ordering::Greater
        || json::cmp(mem, &zero) == Ordering::Greater
    {
        let gib = (booked.at("mem_kb").f() / 1_048_576.0 * 10.0).round() / 10.0;
        format!(
            "; its k3s pods book {} cores and {} GiB",
            booked.at("cpu").text(),
            json::num(gib)
        )
    } else {
        String::new()
    }
}

/// `host-fails`: the done items on stdin (`agent-queue list --json --state done`) as one object,
/// `{"<worker>": {"failed": n, "total": n}}`: the sessions that ended on each worker since `since`
/// (a `+%FT%TZ` stamp, compared as a string), none of them cancelled, and how many of those
/// outcomes were `failed`. The lease holder's own sessions carry no `host:` (or its own name, `me`,
/// which settle reads as none), and one the last holder started is no more this one's, so `me`
/// gets those started since its tenure began (`ten`, an epoch; a start's fractional seconds are
/// cut before it is read). With a tenure shorter than the window its entry carries `since`, that
/// epoch, which the bar's line names in place of the window. With no `me` or no tenure it has no
/// entry: its rate is unread, never a guess.
pub fn host_fails(items: &[Value], since: &str, me: &str, ten: Option<&Value>) -> Value {
    let rate = |v: &[&Value]| {
        let failed = v
            .iter()
            .filter(|i| i.at("outcome").as_str() == Some("failed"))
            .count();
        Value::obj(vec![
            ("failed", json::count(failed)),
            ("total", json::count(v.len())),
        ])
    };
    let empty = Value::Str(String::new());
    let since_v = Value::Str(since.into());
    let ended: Vec<&Value> = items
        .iter()
        .filter(|i| {
            *i.or("outcome", &empty) != Value::Str("cancelled".into())
                && json::cmp(i.or("finished", &empty), &since_v) != Ordering::Less
        })
        .collect();
    let on_worker: Vec<&Value> = ended
        .iter()
        .copied()
        .filter(|i| *i.or("host", &empty) != empty && i.at("host").as_str() != Some(me))
        .collect();
    let mut out: Vec<(String, Value)> = json::group_by(on_worker, |i| i.at("host").clone())
        .into_iter()
        .map(|g| (g[0].at("host").text(), rate(&g)))
        .collect();
    if let Some(t) = ten.filter(|_| !me.is_empty()) {
        let at = t.f();
        let mine: Vec<&Value> = ended
            .iter()
            .copied()
            .filter(|i| {
                let h = i.or("host", &empty).as_str();
                (h == Some("") || h == Some(me))
                    && i.or("started", &empty)
                        .as_str()
                        .and_then(clock::jq_epoch)
                        .unwrap_or(0) as f64
                        >= at
            })
            .collect();
        let mut r = rate(&mine);
        if clock::utc_z(at as i64).as_str() > since {
            r.put("since", t.clone());
        }
        out.push((me.into(), r));
    }
    Value::Obj(out)
}

/// `holder-row`: the snapshot's figures for the lease holder, from the pass's headroom `hr`. Its size
/// and free slots are units_max (its live units plus the ones its memory and the pace target leave)
/// and slots_free, room_why the headroom's, which goes with that size; each null when unread. `why`
/// is the gate that held the pass (`held`); when that held nothing, the hold this machine's own pace
/// puts on local starts (`machine`); and when that is empty too, `full_why` (ar-8387). `probed` is
/// when that why was read, left out when unknown so the probe's own stands: `read`, the headroom's mtime, for its held, which a kick does not
/// rewrite, and `now` for `machine`. `open`: a worker is open, so workers take what is held here.
fn holder_row(hr: &Value, machine: &str, open: bool, read: Value, now: i64) -> Value {
    let takes = if open { "; workers take them" } else { "" };
    let held = hr.at("held").as_str().unwrap_or("");
    let (why, probed) = if !held.is_empty() {
        (held.into(), read)
    } else if !machine.is_empty() {
        let why = format!("starts here held: {machine}{takes}");
        (why, Value::Num(now as f64))
    } else {
        (full_why(hr).map_or_else(String::new, |w| w + takes), read)
    };
    let num = |v: &Value| v.as_f64().map_or(Value::Null, Value::Num);
    let free = hr.at("slots_free").as_f64();
    let mut row = Value::obj(vec![
        ("holder", Value::Bool(true)),
        ("max_live", num(hr.or("units_max", hr.at("max_live")))),
        ("free", free.map_or(Value::Null, |n| Value::Num(n.max(0.0)))),
        ("why", Value::Str(why)),
        ("room_why", hr.at("room_why").clone()),
    ]);
    if probed != Value::Null {
        row.put("probed", probed);
    }
    row
}

/// Why the holder takes no start of its own with nothing held: no run unit is free, for its memory
/// when that sets the size below the pace target. None while one is free or the figures are unread.
fn full_why(hr: &Value) -> Option<String> {
    let max = hr.at("units_max").as_f64()?;
    hr.at("slots_free").as_f64().filter(|n| *n <= 0.0)?;
    let mem = hr.at("max_live").as_f64().is_some_and(|m| max < m);
    let lead = if mem {
        "memory room full"
    } else {
        "run units full"
    };
    let used = match hr.at("live_runs").as_f64() {
        None => format!("the {max} run units are used"),
        Some(n) if n >= max => format!("{n} run units of {max}"),
        Some(n) => format!("{n} run units and the sessions waiting on the human of {max}"),
    };
    let room = match hr.at("room_why").as_str() {
        Some(r) if mem && !r.is_empty() => format!(" (this machine's memory: {r})"),
        _ => String::new(),
    };
    Some(format!("{lead}: {used}{room}"))
}

/// The memory, kB, one settled session is charged: the mean of the `s <kB> <age>` lines of a
/// `mem` section whose age is at least `settle` seconds, whole kB, when that is a kB or more
/// (`mem_figure`). With two or more settled, the largest is set apart: what it holds is already in
/// what the machine holds, and one build in it is no size for a session. A plain mean of two read
/// 82 -> 797 -> 1214 MiB on razer-laptop on 2026-12-28 as one session's build grew to 2.3 GB, and
/// with every young session charged that, its room went from 97 sessions to 0 (ar-11669). The
/// median was not taken: razer's 29 settled sessions that day read 134 MiB by it, 437 by the mean,
/// with builds in a third of them.
pub fn mem_figure(mem: &str, settle: f64) -> Option<i64> {
    let (mut total, mut n, mut top) = (0.0, 0u32, 0.0f64);
    for l in mem.lines() {
        let f: Vec<&str> = l.split_whitespace().collect();
        if let ["s", kb, age, ..] = f[..] {
            if let (Ok(kb), Ok(age)) = (kb.parse::<f64>(), age.parse::<f64>()) {
                if age >= settle {
                    total += kb;
                    n += 1;
                    top = top.max(kb);
                }
            }
        }
    }
    if n > 1 {
        total -= top;
        n -= 1;
    }
    let mean = total / f64::from(n);
    (n > 0 && mean >= 1.0).then_some(mean as i64)
}

/// How many CPUs a cpuset list ("1-7,9-15") names; `None` for an empty or
/// malformed one.
pub fn cpuset_count(list: &str) -> Option<i64> {
    let num = |s: &str| {
        (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            .then(|| s.parse::<i64>().ok())
            .flatten()
    };
    list.split(',')
        .map(|r| match r.split_once('-') {
            Some((a, b)) => Some(num(b)? - num(a)? + 1),
            None => num(r).map(|_| 1),
        })
        .sum()
}

pub(crate) const OPS: &Ops = &[
    ("hosts-text", &[], 0, |c| {
        print!("{}", hosts_text(&json::values(&c.stdin_text()?)));
        Ok(0)
    }),
    ("host-fails", &["--days", "--me"], 0, host_fails_op),
    (
        "holder-row",
        &[
            "--name",
            "--machine",
            "--open",
            "--read",
            "--boot",
            "--fails",
        ],
        0,
        |c| {
            let flag = |k: &str| c.flag(k).unwrap_or("");
            let num = |k: &str| json::tonumber(flag(k)).unwrap_or(Value::Null);
            let (hr, now) = (item(c)?, clock::now());
            let mut row = holder_row(
                &hr,
                flag("--machine"),
                !flag("--open").is_empty(),
                num("--read"),
                now,
            );
            let alerts = super::hostrows::alerts(flag("--name"));
            let fails = json::parse(flag("--fails")).ok_or("holder-row: --fails is no JSON")?;
            row.put("name", Value::Str(need(c, "--name")?.into()));
            row.put("boot", num("--boot"));
            row.put(
                "alerts",
                Value::Arr(alerts.into_iter().map(Value::Str).collect()),
            );
            row.put("fails", fails.at(flag("--name")).clone());
            emit(row.to_json());
            Ok(0)
        },
    ),
];

fn host_fails_op(c: &Call) -> Result<i32, String> {
    let since = clock::utc_z(clock::now_f64() as i64 - int(c, "--days")? * 86_400);
    // The epoch this machine's tenure of the fleet lease began. None when it does not hold it, or the
    // record is unread, so the holder's rate is unread too, never a guess.
    let ten = run(&["fleet-lease", "tenure"], &Opt::quiet());
    let ten = Some(ten.out.trim())
        .filter(|t| ten.code == 0 && !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()))
        .and_then(json::tonumber);
    let items: Result<Vec<Value>, usize> = json::stream(&c.stdin_text()?)
        .map(|v| v.map(|v| v.0))
        .collect();
    let out = match items {
        Ok(items) => host_fails(&items, &since, c.flag("--me").unwrap_or(""), ten.as_ref()),
        Err(_) => Value::Obj(Vec::new()),
    };
    emit(out.to_json());
    Ok(0)
}

// ---- the `hosts` verb ----

/// How long the last pass's hosts snapshot answers `hosts`: DISPATCH_KEPT_MIN minutes. The same 45
/// as PASS_STALE_MIN in the bash entry, which headroom still reads through kept_read until it is
/// native (a test fails if the two drift).
pub(super) const KEPT_MIN: i64 = 45; // mechanism: three passes of the dispatch timer, so one missed pass is no gap

/// `fleet-dispatch hosts [--json] [--live]`, native for the read of the last probe's snapshot
/// (HOSTS_SNAP, a pass's or a kick's) while it is under DISPATCH_KEPT_MIN old: a read now probes
/// every worker, 66 s on the lease holder at load 30 (2026-12-08, ar-7988). That kept read has no
/// lease status, stuck count (the pass runs no ssh for it) or unplaceable items;
/// `--live` reads now. A call the snapshot cannot answer (live, stale, missing, or this machine
/// not the lease holder, whose snapshot is the one to read) is the bash entry's, which hops to the
/// holder or probes every worker.
pub fn verb(args: &[String]) -> i32 {
    let json = args.iter().any(|a| a == "--json");
    let live = args.iter().any(|a| a == "--live");
    let snap = format!("{}/hosts.json", super::worker::state_dir());
    let min = std::env::var("DISPATCH_KEPT_MIN")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(KEPT_MIN);
    let kept = if live {
        None
    } else {
        kept_rows(&snap, min, clock::now())
    };
    match kept {
        Some((rows, at)) if super::hop::reads_here() => {
            print_kept(&rows, at, json);
            0
        }
        _ => bash_hosts(args),
    }
}

/// The machines of a snapshot a pass wrote at most `min` minutes ago (find -mmin -N: its age
/// rounded up to a whole minute is under N), and when it was written. None for a missing, empty, stale or unreadable one, or no minutes.
fn kept_rows(snap: &str, min: i64, now: i64) -> Option<(Vec<Value>, i64)> {
    let meta = std::fs::metadata(snap).ok().filter(|m| m.len() > 0)?;
    let at = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs() as i64;
    if min <= 0 || now - at > (min - 1) * 60 {
        return None;
    }
    let all = json::parse(std::fs::read_to_string(snap).ok()?.trim())?;
    let rows = match all {
        Value::Arr(a) => a,
        Value::Obj(kv) => kv.into_iter().map(|(_, v)| v).collect(),
        _ => return None,
    };
    Some((rows, at))
}

fn print_kept(rows: &[Value], at: i64, json: bool) {
    if json {
        for r in rows {
            emit(r.to_json());
        }
        return;
    }
    if rows.is_empty() {
        crate::call::say("fleet-dispatch", "no fleet workers in the last snapshot");
    } else {
        print!("{}", hosts_text(rows));
    }
    emit(format!(
        "  kept:      from the pass at {}, {} min ago; --live reads now, with the lease status, stuck starts and the queued items no worker can take",
        clock::local_clock(at),
        (clock::now() - at) / 60
    ));
}

/// The bash entry's `hosts`, the same arguments: it hops to the lease holder or reads every worker now.
fn bash_hosts(args: &[String]) -> i32 {
    use std::os::unix::process::CommandExt;
    match super::verbs::bash_entry() {
        Ok(entry) => {
            let err = std::process::Command::new(&entry)
                .arg("hosts")
                .args(args)
                .exec();
            crate::call::say(
                "fleet-dispatch",
                &format!("exec {}: {err}", entry.display()),
            );
            126
        }
        Err(e) => {
            crate::call::say("fleet-dispatch", &e);
            78
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(text: &str) -> Vec<Value> {
        json::values(text)
    }

    #[test]
    fn a_host_row_reads_as_one_line_with_only_the_parts_it_has() {
        let open = r#"{"name":"w1","dest":"u@w1","place":true,"max_live":4,"free":0,"room_why":"","stuck":null,"kit":[],"why":"","harnesses":[],"harness_ready":[],"harness_why":"","missing":[],"booked":null,"booked_why":""}"#;
        assert_eq!(
            hosts_text(&rows(open)),
            "w1\tu@w1\tplaced\t0/4 free\topen\n"
        );
        let full = r#"{"name":"w2","dest":"w2","place":false,"max_live":null,"free":null,"room_why":"mem 2 GiB","stuck":2,"kit":["gpu","unity"],"why":"","harness_ready":["claude","codex"],"harness_why":"gemini (no login)","missing":["repo-a","repo-b"],"booked":{"cpu":1.25,"mem_kb":3355443},"booked_why":""}"#;
        assert_eq!(
            hosts_text(&rows(full)),
            "w2\tw2\tnot placed\t-/- free\topen; mem 2 GiB; 2 stuck at start (no transcript past the reap grace); has gpu, unity; runs claude, codex; cannot run gemini (no login); no checkout of repo-a, repo-b; its k3s pods book 1.25 cores and 3.2 GiB\n"
        );
        let held = r#"{"name":"w3","dest":"w3","place":true,"max_live":2,"free":1,"room_why":"x","stuck":0,"kit":[],"why":"down","harness_ready":[],"harness_why":"","booked":{"cpu":2,"mem_kb":0},"booked_why":"kubectl failed"}"#;
        // NEGATIVE CONTROL: a why wins over the room, a zero stuck says nothing, and an unread
        // booking names why in place of the pods' figures.
        assert_eq!(
            hosts_text(&rows(held)),
            "w3\tw3\tplaced\t1/2 free\tdown; kubectl failed, so its room is the whole-machine check\n"
        );
        // The lease holder's row says so in place of its placement; one the roster does not list has no dest.
        let own = r#"{"name":"me","holder":true,"max_live":28,"free":23,"why":"","kit":["claude"],"harness_ready":["nim"],"harness_why":""}"#;
        assert!(hosts_text(&rows(own))
            .starts_with("me\t-\tholds the lease\t23/28 free\topen; has claude; runs nim"));
        // A row of figures alone, as the snapshot holds for an unlisted holder.
        let bare = r#"{"name":"me","holder":true,"max_live":28,"free":23,"why":""}"#;
        assert_eq!(
            hosts_text(&rows(bare)),
            "me\t-\tholds the lease\t23/28 free\topen\n"
        );
    }

    #[test]
    fn the_holder_s_figures_name_the_hold_then_this_machine_s_pace_then_its_full_units() {
        let row = |hr: &str, machine: &str, open: bool| {
            holder_row(&json::parse(hr).unwrap(), machine, open, Value::Num(5.0), 9).to_json()
        };
        // The gate that held the pass wins over the machine's hold, read when the headroom was.
        assert_eq!(
            row(
                r#"{"max_live":50,"units_max":6,"slots_free":-1,"held":"slots full","room_why":"2 GiB"}"#,
                "load",
                true
            ),
            r#"{"holder":true,"max_live":6,"free":0,"why":"slots full","room_why":"2 GiB","probed":5}"#
        );
        assert_eq!(
            row(r#"{"max_live":50,"slots_free":34,"held":""}"#, "load", true),
            r#"{"holder":true,"max_live":50,"free":34,"why":"starts here held: load; workers take them","room_why":null,"probed":9}"#
        );
        // NEGATIVE CONTROL: an unread headroom is nulls, which clear the probe's figures, never a 0; its
        // read time is left out, so the probe's stands.
        assert_eq!(
            holder_row(&Value::Null, "", true, Value::Null, 9).to_json(),
            r#"{"holder":true,"max_live":null,"free":null,"why":"","room_why":null}"#
        );
    }

    #[test]
    fn a_holder_with_no_free_unit_says_whether_its_memory_or_the_target_is_full() {
        let why = |hr: &str| full_why(&json::parse(hr).unwrap());
        assert_eq!(
            why(r#"{"max_live":50,"units_max":6,"live_runs":8,"slots_free":0,"room_why":"6 GiB"}"#)
                .unwrap(),
            "memory room full: 8 run units of 6 (this machine's memory: 6 GiB)"
        );
        assert_eq!(
            why(r#"{"max_live":50,"units_max":6,"live_runs":4,"slots_free":0}"#).unwrap(),
            "memory room full: 4 run units and the sessions waiting on the human of 6"
        );
        assert_eq!(
            why(r#"{"max_live":6,"units_max":6,"slots_free":0,"room_why":"6 GiB"}"#).unwrap(),
            "run units full: the 6 run units are used"
        );
        // NEGATIVE CONTROL: a free unit, or a size that is unread, names nothing.
        assert_eq!(why(r#"{"units_max":6,"slots_free":2}"#), None);
        assert_eq!(why(r#"{"slots_free":0}"#), None);
    }

    fn items() -> Vec<Value> {
        rows(concat!(
            r#"{"host":"w1","outcome":"failed","finished":"2026-12-18T10:00:00Z","started":"2026-12-18T09:00:00Z"}
"#,
            r#"{"host":"w1","outcome":"ok","finished":"2026-12-18T11:00:00Z"}
"#,
            r#"{"host":"w1","outcome":"cancelled","finished":"2026-12-18T11:00:00Z"}
"#,
            r#"{"host":"w2","outcome":"ok","finished":"2026-12-01T00:00:00Z"}
"#,
            r#"{"host":"","outcome":"failed","finished":"2026-12-18T12:00:00Z","started":"2026-12-18T11:00:00.52Z"}
"#,
            r#"{"host":"me","outcome":"ok","finished":"2026-12-18T12:00:00Z","started":"2026-12-17T00:00:00Z"}
"#,
            r#"{"outcome":"ok","finished":"2026-12-18T13:00:00Z","started":"2026-12-18T12:30:00Z"}"#,
        ))
    }

    #[test]
    fn each_worker_gets_its_rate_and_the_holder_its_own_since_its_tenure() {
        let since = "2026-12-11T13:00:00Z";
        assert_eq!(
            host_fails(&items(), since, "", None).to_json(),
            r#"{"me":{"failed":0,"total":1},"w1":{"failed":1,"total":2}}"#
        );
        let ten = json::tonumber("1766055600").unwrap(); // 2025-12-18T11:00:00Z, before since
        assert_eq!(
            host_fails(&items(), since, "me", Some(&ten)).to_json(),
            r#"{"w1":{"failed":1,"total":2},"me":{"failed":1,"total":3}}"#
        );
        let ten = json::tonumber("1797591600").unwrap(); // 2026-12-18T11:00:00Z, inside the window
        assert_eq!(
            host_fails(&items(), since, "me", Some(&ten)).to_json(),
            r#"{"w1":{"failed":1,"total":2},"me":{"failed":1,"total":2,"since":1797591600}}"#
        );
        // NEGATIVE CONTROL: no holder, or no tenure, gives the holder no entry, never a 0 of 0.
        assert_eq!(
            host_fails(&items(), since, "me", None).to_json(),
            r#"{"w1":{"failed":1,"total":2}}"#
        );
        assert_eq!(host_fails(&[], since, "", None).to_json(), "{}");
    }

    #[test]
    fn a_session_is_charged_the_mean_of_the_settled_ones_but_the_largest() {
        let mem = "mem 100 50 - - - 0 0\ns 3000 600\ns 1000 900\ns 2000 400\ns 9000 10\nx 5 5\n";
        // 9000 is young, 3000 the largest settled one, set apart
        assert_eq!(mem_figure(mem, 300.0), Some(1500));
        // one settled is its own figure: nothing to set apart
        assert_eq!(mem_figure(mem, 700.0), Some(1000));
        // the mean truncates to whole kB
        assert_eq!(mem_figure("s 1 9\ns 2 9\ns 9 9\n", 5.0), Some(1));
        // NEGATIVE CONTROL: none settled, a mean under 1 kB, and a section with no session line
        assert_eq!(mem_figure(mem, 1000.0), None);
        assert_eq!(mem_figure("s 0 900\n", 300.0), None);
        assert_eq!(mem_figure("mem 1 1 - - - 0 0\n", 0.0), None);
        assert_eq!(mem_figure("", 0.0), None);
    }

    #[test]
    fn one_build_does_not_move_the_figure_razer_2026_12_28() {
        // Replay, MiB: two settled sessions at 82 while one of them grew to 1500 then 2346 for a
        // build. The mean read 82 -> 791 -> 1214 and razer-laptop's room went 97 -> 0 (ar-11669).
        let at = |build: i64| format!("s {} 3600\ns {} 3600\n", 82 * 1024, build * 1024);
        for build in [82, 1500, 2346] {
            assert_eq!(
                mem_figure(&at(build), 300.0),
                Some(82 * 1024),
                "build at {build} MiB"
            );
        }
        // NEGATIVE CONTROL: a second build does move it (to 791 MiB), so a host where builds are
        // the usual size is charged for them.
        let most = "s 83968 3600\ns 1536000 3600\ns 2402304 3600\n";
        assert_eq!(mem_figure(most, 300.0), Some(809984));
    }

    #[test]
    fn a_cpuset_list_counts_its_cpus() {
        assert_eq!(cpuset_count("1-7,9-15"), Some(14));
        assert_eq!(cpuset_count("3"), Some(1));
        assert_eq!(cpuset_count("0,2-3"), Some(3));
        // NEGATIVE CONTROL: empty, a gap, a stray character and a three-part range are none
        assert_eq!(cpuset_count(""), None);
        assert_eq!(cpuset_count("1-"), None);
        assert_eq!(cpuset_count("1,,2"), None);
        assert_eq!(cpuset_count("a-b"), None);
        assert_eq!(cpuset_count("1-2-3"), None);
        assert_eq!(cpuset_count("1-2,"), None);
    }

    #[test]
    fn the_kept_minutes_are_the_entry_s_pass_stale_minutes() {
        let entry = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../fleet-dispatch/fleet-dispatch"
        ))
        .unwrap();
        assert!(entry.contains(&format!("\nPASS_STALE_MIN={KEPT_MIN} ")));
    }

    #[test]
    fn a_snapshot_answers_while_it_is_younger_than_the_minutes_the_holder_s_row_with_it() {
        let s = crate::test_util::Scratch::new("kept");
        let snap = s.0.join("hosts.json");
        std::fs::write(
            &snap,
            r#"[{"name":"a","holder":false},{"name":"me","holder":true}]"#,
        )
        .unwrap();
        let p = snap.to_str().unwrap();
        let at = std::fs::metadata(&snap).unwrap().modified().unwrap();
        let at = at.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
        let (rows, t) = kept_rows(p, 45, at + 60).unwrap();
        assert_eq!((rows.len(), t), (2, at));
        assert_eq!(rows[1].at("name").text(), "me");
        // NEGATIVE CONTROL: a snapshot 45 minutes old, or minutes of 0 (read now), is no answer
        assert!(kept_rows(p, 45, at + 45 * 60).is_none());
        assert!(kept_rows(p, 0, at).is_none());
        assert!(kept_rows("/nonexistent/hosts.json", 45, at).is_none());
    }
}
