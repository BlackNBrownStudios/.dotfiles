//! The fleet's workers as `fleet-dispatch hosts` shows them and the hosts snapshot carries them:
//! each `host_rows` line as the line a human reads, and each worker's session failure rate.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! hosts-text                             host_rows' JSON lines -> one line a worker (hosts.sh)
//! host-fails --days N [--me H --ten E]   `agent-queue list --json --state done` -> each worker's failure rate; `{}` for a list that does not read (hosts.sh)

use super::op::{int, Ops};
use crate::call::{emit, Call};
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

pub(crate) const OPS: &Ops = &[
    ("hosts-text", &[], 0, |c| {
        print!("{}", hosts_text(&json::values(&c.stdin_text()?)));
        Ok(0)
    }),
    ("host-fails", &["--days", "--me", "--ten"], 0, host_fails_op),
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
}
