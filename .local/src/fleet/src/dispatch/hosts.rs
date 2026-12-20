//! The fleet's workers as `fleet-dispatch hosts` shows them and the hosts snapshot carries them:
//! each `host_rows` line as the line a human reads, and each worker's session failure rate.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! hosts-text                             host_rows' JSON lines -> one line a worker (hosts.sh)
//! host-fails --days N [--me H --ten E]   `agent-queue list --json --state done` -> each worker's failure rate; `{}` for a list that does not read (hosts.sh)
//! mem-figure --settle S [--default KB] < mem   the kB one settled session is charged: the mean of the `s <kB> <age>` lines of a cmd_mem section at least S seconds old, else KB, else nothing (hosts.sh)
//! cpuset-count LIST                      how many CPUs a cpuset list ("1-7,9-15") names; nothing for an empty or malformed one (hosts.sh)

use super::op::{int, Ops};
use crate::call::{emit, need, Call};
use crate::clock;
use crate::json::{self, Value};
use std::cmp::Ordering;

/// `hosts-text`: one tab-separated line a worker from host_rows' JSON lines (`hosts --json`): its
/// name, ssh dest, placement, free over size, then why it takes none (or `open`), and its stuck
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
        r.at("dest").text(),
        if r.at("place").truthy() {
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
    if *r.at("harness_why") != empty {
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

/// The memory, kB, one settled session is charged: the mean of the `s <kB> <age>` lines of a
/// `cmd_mem` section whose age is at least `settle` seconds, whole kB, when that is a kB or more
/// (`mem_figure`).
pub fn mem_figure(mem: &str, settle: f64) -> Option<i64> {
    let (mut total, mut n) = (0.0, 0u32);
    for l in mem.lines() {
        let f: Vec<&str> = l.split_whitespace().collect();
        if let ["s", kb, age, ..] = f[..] {
            if let (Ok(kb), Ok(age)) = (kb.parse::<f64>(), age.parse::<f64>()) {
                if age >= settle {
                    total += kb;
                    n += 1;
                }
            }
        }
    }
    let mean = total / f64::from(n);
    (n > 0 && mean >= 1.0).then_some(mean as i64)
}

/// How many CPUs a cpuset list ("1-7,9-15") names (`cpuset_count`); `None` for an empty or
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
    ("host-fails", &["--days", "--me", "--ten"], 0, host_fails_op),
    ("mem-figure", &["--settle", "--default"], 0, |c| {
        let settle = need(c, "--settle")?
            .parse()
            .map_err(|_| "mem-figure: --settle is no number".to_string())?;
        match (mem_figure(&c.stdin_text()?, settle), c.flag("--default")) {
            (Some(kb), _) => emit(kb.to_string()),
            (None, Some(d)) => emit(d),
            (None, None) => {}
        }
        Ok(0)
    }),
    ("cpuset-count", &[], 1, |c| {
        if let Some(n) = cpuset_count(c.word(0, "a cpuset list")?) {
            emit(n.to_string());
        }
        Ok(0)
    }),
];

fn host_fails_op(c: &Call) -> Result<i32, String> {
    let since = clock::utc_z(clock::now_f64() as i64 - int(c, "--days")? * 86_400);
    let ten = c.flag("--ten").and_then(json::tonumber);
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
/// as PASS_STALE_MIN in the bash entry, which headroom and stats still read through kept_read until
/// they are native (a test fails if the two drift).
const KEPT_MIN: i64 = 45; // mechanism: three passes of the dispatch timer, so one missed pass is no gap

/// `fleet-dispatch hosts [--json] [--live]`, native for the read of the last probe's snapshot
/// (HOSTS_SNAP, a pass's or a kick's) while it is under DISPATCH_KEPT_MIN old: a read now probes
/// every worker, 66 s on the lease holder at load 30 (2026-12-08, ar-7988). That kept read has no
/// lease status, holder room, stuck count (the pass runs no ssh for it) or unplaceable items;
/// `--live` reads now. A call the snapshot cannot answer (live, stale, missing, or this machine
/// not the lease holder, whose snapshot is the one to read) is the bash entry's, which hops to the
/// holder or probes every worker.
pub fn verb(args: &[String]) -> i32 {
    let json = args.iter().any(|a| a == "--json");
    let live = args.iter().any(|a| a == "--live");
    let snap = format!(
        "{}/hosts.json",
        std::env::var("FLEET_DISPATCH_STATE")
            .ok()
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| format!(
                "{}/.local/state/agentctl/dispatch",
                std::env::var("HOME").unwrap_or_default()
            ))
    );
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
        Some((rows, at)) if reads_here() => {
            print_kept(&rows, at, json);
            0
        }
        _ => bash_hosts(args),
    }
}

/// The workers of a snapshot a pass wrote at most `min` minutes ago (find -mmin -N: its age
/// rounded up to a whole minute is under N), the holder's own row left out, and when it was
/// written. None for a missing, empty, stale or unreadable one, or no minutes.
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
    let rows = rows
        .into_iter()
        .filter(|r| *r.at("holder") != Value::Bool(true))
        .collect();
    Some((rows, at))
}

/// reads_here: this machine is where the read is answered: a hop's own call, or the fleet lease is
/// not held by another (`fleet-lease held` says 1 only then).
fn reads_here() -> bool {
    if std::env::var("FLEET_DISPATCH_HOP").is_ok_and(|v| !v.is_empty()) {
        return true;
    }
    let lease = std::env::var("FLEET_LEASE")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "fleet-lease".to_string());
    crate::ask::sys::run(&[&lease, "held"], &crate::ask::sys::Opt::silent()).code != 1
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
    let entry = crate::front::own_exe()
        .map_err(|e| e.to_string())
        .and_then(|e| crate::front::bash_dir(&e, "fleet-dispatch"))
        .map(|d| d.join("fleet-dispatch"));
    match entry {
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
    fn a_session_is_charged_the_mean_of_the_settled_ones() {
        let mem = "mem 100 50 - - - 0 0\ns 3000 600\ns 1000 900\ns 9000 10\nx 5 5\n";
        assert_eq!(mem_figure(mem, 300.0), Some(2000));
        assert_eq!(mem_figure(mem, 700.0), Some(1000));
        // the mean truncates to whole kB
        assert_eq!(mem_figure("s 1 9\ns 2 9\n", 5.0), Some(1));
        // NEGATIVE CONTROL: none settled, a mean under 1 kB, and a section with no session line
        assert_eq!(mem_figure(mem, 1000.0), None);
        assert_eq!(mem_figure("s 0 900\n", 300.0), None);
        assert_eq!(mem_figure("mem 1 1 - - - 0 0\n", 0.0), None);
        assert_eq!(mem_figure("", 0.0), None);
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
    fn a_snapshot_answers_while_it_is_younger_than_the_minutes_and_leaves_the_holder_out() {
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
        assert_eq!((rows.len(), t), (1, at));
        assert_eq!(rows[0].at("name").text(), "a");
        // NEGATIVE CONTROL: a snapshot 45 minutes old, or minutes of 0 (read now), is no answer
        assert!(kept_rows(p, 45, at + 45 * 60).is_none());
        assert!(kept_rows(p, 0, at).is_none());
        assert!(kept_rows("/nonexistent/hosts.json", 45, at).is_none());
    }
}
