//! `stats`: one JSON object for the feed (agent-mqtt-publish summary/dispatch), numbers wherever a
//! number will do, because mqtt2prom keeps nothing else. What could not be read is left out, so a
//! chip reads - and never 0; only an unreadable queue fails the verb.
//!
//! `--room` prints the fleet's slot count alone (`room_slots`, headroom's `fleet_max`: the live sessions plus every free
//! run unit, this machine's and the placed workers'), from the headroom file: fleet-bench wants the slot count,
//! not the queue, board and log reads behind the rest, which took 2.4 s of its read (ar-1737).
//! `--kick` is kick.rs. The starved verdict is not here: the queue-starved watch publishes it, and
//! computing it again made stats take 18 s of the publisher's lock (ar-2310). Its record is read.

use super::{hop, hosts, kick, locks, pace, pass_log, records, rowfacts, runnow, starve, status};
use super::{sys, worker};
use crate::dispatch_constants::{DISPATCH_ASK_FRESH_H, DISPATCH_FLAP_MOVES, DISPATCH_STARVED_MIN};
use fleet_base::call::{emit, say, strs};
use fleet_base::clock;
use fleet_base::json::{self, count, Value};
use fleet_store::queue::hub;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// Who writes a reap move in the chain record (REAP_BY of the bash `reap_move`).
pub(super) const REAP_BY: &str = "fleet-dispatch-reap"; // mechanism: the actor name the record's lines carry

/// The pass-wide holds of gates.tsv, each published as a 0/1.
const HOLDS: [&str; 8] = [
    "hold", "restore", "room", "usage", "machine", "pace", "units", "state",
];

fn whole(n: i64) -> Value {
    Value::Num(n as f64)
}

fn maybe(n: Option<i64>) -> Value {
    n.map_or(Value::Null, whole)
}

/// What a tool printed as JSON; None when it failed or printed none.
fn read_json(words: &[&str]) -> Option<Value> {
    let r = sys::read(words, None);
    json::parse(&r.out).filter(|_| r.ok())
}

/// The headroom record the last pass wrote at `dir`, while it is under three passes old.
fn headroom(dir: &Path) -> Option<Value> {
    json::parse(&status::kept(&dir.join("headroom.json"), hosts::KEPT_MIN)?)
}

/// `stats --room`. Off the holder it reads the copy the holder's pass pushed (headroom.rs write_op), so it
/// makes no hop; `{}` when the record is stale.
pub fn room() -> String {
    let hr = if hop::reads_here() {
        headroom(&sys::dir())
    } else {
        let state = worker::setting("XDG_STATE_HOME", || {
            let home = agent_core::session::home();
            home.join(".local/state").display().to_string()
        });
        headroom(&Path::new(&state).join("agentctl/dispatch"))
    };
    let slots = |h: Value| ("room_slots", h.at("fleet_max").clone());
    Value::obj(hr.map(slots).into_iter().collect()).to_json()
}

/// The queue's flow by the hour, from `notes log --steps`: arrivals at queued, running and done over
/// 1h, 6h and 24h, and the day's failed ones.
fn flow(log: &Value) -> Value {
    let step = |name: &str| {
        let hit = log
            .at("steps")
            .items()
            .iter()
            .find(|s| s.at("step").as_str() == Some(name));
        hit.cloned().unwrap_or(Value::Null)
    };
    let at = [
        ("added", step("queued")),
        ("started", step("running")),
        ("done", step("done")),
    ];
    let mut out = Value::Obj(Vec::new());
    for h in ["1h", "6h", "24h"] {
        for (word, s) in &at {
            out.put(&format!("{word}_{h}"), s.at(&format!("in_{h}")).clone());
        }
    }
    out.put("failed_24h", at[2].1.at("done_failed").clone());
    out
}

/// One open sprint: `rows_in` is the unstarted agent rows it does not hold, which dispatch ranks as
/// its own, and `days_left` its due day minus the board's today, negative once overdue.
fn sprint(s: &Value, today: Option<i64>) -> Value {
    let due = s.at("due").as_str().and_then(clock::day_num);
    Value::obj(vec![
        ("project", s.at("project").clone()),
        ("version", s.at("version").clone()),
        ("size", s.at("committed").clone()),
        ("rows_in", Value::Num(s.at("uncommitted").len())),
        ("rows_out", s.at("done").clone()),
        ("opened", s.at("opened").clone()),
        ("due", s.at("due").clone()),
        ("days_left", maybe(due.zip(today).map(|(d, t)| d - t))),
    ])
}

/// The agent board per project (ar-3461): its open rows, those filed today (by the filed day, else
/// the since day; closed ones too), those closed today and in 7 days with a PR on them (shipped work,
/// no dup or drop), and `days_left`, open over the 7-day closed average. A row with no project sits
/// under "-", so the open counts sum to board_agent.
fn projects(board: &Value, today: &str) -> Value {
    let rows = board.at("rows").items().iter().map(|r| (r, true));
    let done = board.at("done").items().iter().map(|r| (r, false));
    let agent: Vec<_> = rows
        .chain(done)
        .filter(|(r, _)| r.at("owner").as_str() == Some("agent"))
        .collect();
    let name = |r: &Value| r.at("project").as_str().unwrap_or("-").to_string();
    let is_today = |v: &Value| v.as_str() == Some(today);
    let mut out = Value::Obj(Vec::new());
    for g in json::group_by(agent, |(r, _)| Value::Str(name(r))) {
        let n = |f: &dyn Fn(&Value, bool) -> bool| g.iter().filter(|(r, o)| f(r, *o)).count();
        let shipped = |r: &Value, open: bool| !open && r.at("prs").len() > 0.0;
        let (open, week) = (n(&|_, o| o), n(&shipped));
        let left = (open as f64 / (week as f64 / 7.0) * 10.0).round() / 10.0;
        let row = Value::obj(vec![
            ("open", count(open)),
            (
                "filed_today",
                count(n(&|r, _| is_today(r.or("filed", r.at("since"))))),
            ),
            (
                "closed_today",
                count(n(&|r, o| shipped(r, o) && is_today(r.at("closed")))),
            ),
            ("closed_7d", count(week)),
            (
                "days_left",
                if week > 0 {
                    Value::Num(left)
                } else {
                    Value::Null
                },
            ),
        ]);
        out.put(&name(g[0].0), row);
    }
    out
}

/// The board's part, from `notes board --json --done-days 7`; nothing when it has no totals.
fn board(b: &Value) -> Vec<(&'static str, Value)> {
    let totals = b.at("totals");
    if totals.at("open") == &Value::Null {
        return Vec::new();
    }
    let today = b.at("today").as_str();
    let mut out = vec![("board_agent", totals.at("agent").clone())];
    if let Value::Arr(all) = b.at("sprints") {
        let open = all.iter().filter(|s| s.at("queued") != &Value::Bool(true));
        let day = today.and_then(clock::day_num);
        out.push((
            "sprints",
            Value::Arr(open.map(|s| sprint(s, day)).collect()),
        ));
    }
    if let (Some(today), Value::Arr(_)) = (today, b.at("rows")) {
        out.push(("board_projects", projects(b, today)));
    }
    out
}

/// The hour's reap moves, and the items moved `flap` or more times where reap made the same move
/// twice in a row with no start between: something else undid the first heal (running -> waiting
/// twice, 2026-11-04). Moves that alternate follow a session asking and being answered, which is reap
/// working (2026-11-10), so a reap misreading the panel the same way is not caught here.
fn flapping(events: &[String], flap: i64) -> Vec<(&'static str, Value)> {
    let ev: Vec<Vec<&str>> = events.iter().map(|l| l.split(' ').collect()).collect();
    let is_move = |e: &[&str]| e.first() == Some(&"move");
    let same = |a: &[&str], b: &[&str]| is_move(b) && a.get(2..) == b.get(2..);
    let moves = ev.iter().filter(|e| is_move(e)).count();
    let slug = |e: &Vec<&str>| Value::Str(e.get(1).unwrap_or(&"").to_string());
    let undone: Vec<Value> = json::group_by(ev, slug)
        .into_iter()
        .filter(|m| m.iter().filter(|e| is_move(e)).count() as i64 >= flap)
        .filter(|m| m.windows(2).any(|w| same(&w[0], &w[1])))
        .map(|m| slug(&m[0]))
        .collect();
    vec![
        ("reaped_1h", count(moves)),
        ("flapping_items", count(undone.len())),
        ("flapping", Value::Arr(undone)),
    ]
}

/// The runnable items' counts and oldest ages: all, the urgent (urgent items and fresh asks,
/// `runs_now`) and the high ones that are not urgent.
fn runnable(q: &[Value], now: i64, h: f64) -> Result<Vec<(&'static str, Value)>, String> {
    let (mut urgent, mut high) = (Vec::new(), Vec::new());
    for it in q {
        if runnow::runs_now(it, now, h)? {
            urgent.push(it);
        } else if it.at("priority").as_str() == Some("high") {
            high.push(it);
        }
    }
    let age = |v: &[&Value]| {
        let oldest = v.iter().filter_map(|i| i.at("t").as_f64()).reduce(f64::min);
        oldest.map_or(Value::Null, |t| Value::Num(now as f64 - t))
    };
    Ok(vec![
        ("state", count(q.len())),
        ("runnable", count(q.len())),
        ("runnable_urgent", count(urgent.len())),
        ("runnable_high", count(high.len())),
        ("oldest_runnable_s", age(&q.iter().collect::<Vec<_>>())),
        ("oldest_urgent_s", age(&urgent)),
        ("oldest_high_s", age(&high)),
    ])
}

/// The room the last pass had, with its pass-wide hold as a 0/1 a gate.
fn room_fields(hr: &Value) -> Vec<(String, Value)> {
    let keys = [
        "live_runs",
        "units_max",
        "live_hand",
        "load",
        "load_cap",
        "load_at_hold",
        "load1",
        "cpu_busy",
        "total_live",
    ];
    let held = hr.at("held_kind").as_str();
    let kv = keys.map(|k| (format!("room_{k}"), hr.at(k).clone()));
    let holds = HOLDS.map(|k| (format!("room_held_{k}"), count((held == Some(k)).into())));
    kv.into_iter().chain(holds).collect()
}

/// agent-queue's listing of `state`, read in this process.
fn items(state: &str) -> Result<Vec<Value>, String> {
    let args = strs(&["list", "--json", "--state", state]);
    let text = hub::run(&args).unwrap_or_else(|| Err("list is no read verb".into()));
    let text = text.map_err(|e| format!("runnable: agent-queue list failed: {}", e.trim()))?;
    json::slurp(&text, "agent-queue list")
}

/// The tuning the numbers are judged by.
struct Tuning {
    fresh_h: f64,
    flap: i64,
    starved_min: f64,
}

fn tuning() -> Tuning {
    Tuning {
        fresh_h: DISPATCH_ASK_FRESH_H as f64,
        flap: DISPATCH_FLAP_MOVES,
        starved_min: DISPATCH_STARVED_MIN as f64,
    }
}

/// The items of each active state, as `agent-queue stats` counts them.
fn counts(active: &[Value]) -> Vec<(&'static str, Value)> {
    ["queued", "running", "review"]
        .map(|s| {
            let at = active.iter().filter(|i| i.at("state").as_str() == Some(s));
            (s, count(at.count()))
        })
        .to_vec()
}

/// The whole document, in the order the bash verb printed it.
fn stats(t: &Tuning) -> Result<Value, String> {
    let now = clock::now();
    let (queued, active) = (items("queued")?, items("active")?);
    let q = locks::read(&queued, &active, |_| None)?.kept;
    let env = fleet_store::proof::Env::from_env();
    let hr = headroom(&sys::dir()).unwrap_or(Value::Null);
    let held = fleet_store::proof::held(&env, sys::TOOL);
    let held = held.and_then(|h| h.split(' ').next()?.parse::<i64>().ok());
    let pass = std::fs::metadata(env.state_dir.join("fleet-dispatch/last-outcome"));
    // One read of the two days' chain record answers both the last run start and the hour's moves.
    let r = sys::read(&["notes", "log", "--days", "2", "--json"], None);
    let (log, cut_short) = records::slurp_lenient(&r.out);
    let (events, fault) = records::hour_events(&log, now - 3600, REAP_BY);
    let recorded = r.ok() && !cut_short && fault.is_none();
    let text = |p: std::path::PathBuf| std::fs::read_to_string(p).unwrap_or_default();
    let cut = pass_log::steps_cut(&text(sys::dir().join("pass-steps.jsonl")));
    let focus = rowfacts::focus_projects(&sys::read(&["notes", "projects", "--prios"], None).out);

    let mut out = Value::obj(runnable(&q, now, t.fresh_h)?);
    let mut add = |kv: Vec<(&str, Value)>| kv.into_iter().for_each(|(k, v)| out.put(k, v));
    add(vec![
        ("last_pass_epoch", maybe(pass.ok().map(|m| m.mtime()))),
        (
            "last_run_start_epoch",
            maybe(pace::last_run_start(&log).filter(|_| r.ok())),
        ),
        ("passes_cut", count(cut)),
        ("record_unreadable", count((!recorded).into())),
        ("could_start", hr.at("could_start").clone()),
        ("held_s", whole(held.map_or(0, |h| now - h))),
        ("focus_projects", count(focus.split_whitespace().count())),
    ]);
    if recorded {
        add(flapping(&events, t.flap));
    }
    let days = ["notes", "board", "--json", "--done-days", "7"];
    add(read_json(&days).map(|b| board(&b)).unwrap_or_default());
    let starved = text(Path::new(&worker::state_dir()).join("starved.json"));
    let docs = [
        starve::starve_fresh(&starved, clock::now_f64(), t.starved_min),
        Some(Value::obj(counts(&active))),
        read_json(&["notes", "log", "--steps", "--json"]).map(|l| flow(&l)),
    ];
    for doc in docs.into_iter().flatten() {
        if let Value::Obj(kv) = doc {
            kv.into_iter().for_each(|(k, v)| out.put(&k, v));
        }
    }
    if hr != Value::Null {
        room_fields(&hr)
            .into_iter()
            .for_each(|(k, v)| out.put(&k, v));
    }
    Ok(out)
}

pub fn verb(args: &[String]) -> i32 {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words[..] {
        [] | [""] | ["--kick", ..] => {}
        ["--room", ..] => {
            emit(room());
            return 0;
        }
        _ => {
            eprintln!("usage: fleet-dispatch stats [--room | --kick [days]]");
            return 2;
        }
    }
    if !hop::reads_here() {
        return hop::holder_hop("stats", args);
    }
    if words.first() == Some(&"--kick") {
        return kick::verb(&args[1..]);
    }
    let tuning = tuning();
    match stats(&tuning) {
        Ok(v) => {
            emit(v.to_json());
            0
        }
        Err(why) => {
            say(sys::TOOL, &why);
            emit(r#"{"error":"agent-queue unreadable"}"#);
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::calls::Script;

    fn js(t: &str) -> Value {
        json::parse(t).unwrap()
    }

    fn obj(kv: Vec<(&str, Value)>) -> String {
        Value::obj(kv).to_json()
    }

    #[test]
    fn the_flow_is_each_steps_arrivals_by_the_hour() {
        let l = js(
            r#"{"steps":[{"step":"queued","in_1h":1,"in_6h":2,"in_24h":3},
            {"step":"done","in_1h":4,"in_6h":5,"in_24h":6,"done_failed":7}]}"#,
        );
        assert_eq!(
            flow(&l).to_json(),
            r#"{"added_1h":1,"started_1h":null,"done_1h":4,"added_6h":2,"started_6h":null,"done_6h":5,"added_24h":3,"started_24h":null,"done_24h":6,"failed_24h":7}"#
        );
    }

    /// An unread record leaves its keys out of the document, never 0 (ar-5886).
    #[test]
    fn a_record_that_does_not_read_gives_no_document() {
        let s = Script::new();
        s.on("notes log --steps", 1, r#"{"steps":[]}"#, "")
            .ok("notes log --steps", "torn{")
            .ok("notes log --steps", r#"{"steps":[]}"#);
        let read = || read_json(&["notes", "log", "--steps", "--json"]);
        assert_eq!((read(), read()), (None, None));
        // NEGATIVE CONTROL: one that reads
        assert_eq!(read(), Some(js(r#"{"steps":[]}"#)));
    }

    #[test]
    fn the_board_part_counts_agent_rows_by_project() {
        let b = js(r#"{"today":"2026-12-21","totals":{"open":3,"agent":2},
          "sprints":[{"project":"a","version":"1","committed":4,"uncommitted":[1,2],"done":1,"opened":"2026-12-20","due":"2026-12-19"},
                     {"project":"b","queued":true}],
          "rows":[{"owner":"agent","project":"a","since":"2026-12-21"},{"owner":"agent","filed":"2026-12-01"},{"owner":"me","project":"a"}],
          "done":[{"owner":"agent","project":"a","closed":"2026-12-21","prs":["x"]},{"owner":"agent","project":"a","closed":"2026-12-21","prs":[]}]}"#);
        assert_eq!(
            obj(board(&b)),
            r#"{"board_agent":2,"sprints":[{"project":"a","version":"1","size":4,"rows_in":2,"rows_out":1,"opened":"2026-12-20","due":"2026-12-19","days_left":-2}],"board_projects":{"-":{"open":1,"filed_today":0,"closed_today":0,"closed_7d":0,"days_left":null},"a":{"open":1,"filed_today":1,"closed_today":1,"closed_7d":1,"days_left":7}}}"#
        );
        // NEGATIVE CONTROL: a board that did not read has no count to give
        assert_eq!(obj(board(&js(r#"{"rows":[]}"#))), "{}");
    }

    #[test]
    fn a_flap_is_the_same_move_twice_in_a_row() {
        let ev = |l: &[&str]| obj(flapping(&strs(l), 2));
        assert_eq!(
            ev(&[
                "move a running waiting",
                "move b running done",
                "move a running waiting"
            ]),
            r#"{"reaped_1h":3,"flapping_items":1,"flapping":["a"]}"#
        );
        // NEGATIVE CONTROLS: a start between the two, and moves that alternate
        for l in [
            [
                "move a running waiting",
                "start a - running",
                "move a running waiting",
            ],
            [
                "move a running waiting",
                "move a waiting running",
                "move a running waiting",
            ],
        ] {
            assert!(ev(&l).ends_with(r#""flapping_items":0,"flapping":[]}"#));
        }
    }

    #[test]
    fn urgent_and_high_items_are_counted_apart() {
        let q = [
            js(r#"{"priority":"urgent","t":100}"#),
            js(r#"{"priority":"high","t":400}"#),
            js(r#"{"priority":"medium"}"#),
        ];
        assert_eq!(
            obj(runnable(&q, 1000, 2.0).unwrap()),
            r#"{"state":3,"runnable":3,"runnable_urgent":1,"runnable_high":1,"oldest_runnable_s":900,"oldest_urgent_s":900,"oldest_high_s":600}"#
        );
    }

    #[test]
    fn runnable_urgent_counts_only_urgent_items_a_start_would_take() {
        let now = 1_800_000_000;
        let old = clock::utc_z(now - 3 * 3600);
        let it = |slug: &str, prio: &str, extra: &str| {
            js(&format!(
                r#"{{"slug":"{slug}","priority":"{prio}","agent":"claude","queued":"{old}"{extra}}}"#
            ))
        };
        // read: runnable_urgent, runnable_high, oldest_urgent_s and oldest_high_s, as the verb splits the queue.
        let read = |q: &[Value]| {
            let kept = super::locks::split(q, &[], &Default::default(), |_| None).kept;
            let doc = obj(runnable(&kept, now, DISPATCH_ASK_FRESH_H as f64).unwrap());
            let keys = [
                "runnable_urgent",
                "runnable_high",
                "oldest_urgent_s",
                "oldest_high_s",
            ];
            keys.map(|k| js(&doc).at(k).to_json()).join(" ")
        };
        let mut q = vec![
            it("urgent-ok", "urgent", ""),
            it("urgent-chained", "urgent", r#","hold":"after never-done""#),
            it("high-a", "high", ""),
            it("high-b", "high", ""),
            it("urgent-gateway", "urgent", ""),
        ];
        q[4].put("agent", Value::Str("opencode".into()));
        assert_eq!(read(&q), "2 2 10800 10800");
        // No urgent item a start would take: none counted and no age, not the high ones' age.
        q.retain(|i| !matches!(i.at("slug").as_str(), Some("urgent-ok" | "urgent-gateway")));
        assert_eq!(read(&q), "0 2 null 10800");
        // A fresh ask counts as urgent and not as high, since it runs now as one does (runs_now, ar-3468).
        let high_a = q
            .iter_mut()
            .find(|i| i.at("slug").as_str() == Some("high-a"));
        let high_a = high_a.unwrap();
        high_a.put("asked", Value::Str(clock::utc_z(now)[..10].into()));
        high_a.put("tags", Value::Str("requested".into()));
        assert!(read(&q).starts_with("1 1 "));
    }

    #[test]
    fn board_projects_is_each_projects_open_rows_shipped_and_days_left() {
        let b = js(r#"{"today":"2026-11-30","totals":{"open":5,"agent":4},
          "rows":[{"owner":"agent","project":"ops","state":"open","filed":"2026-11-30","since":null},
                  {"owner":"agent","project":"ops","state":"doing","filed":null,"since":"2026-11-20"},
                  {"owner":"agent","project":"game","state":"open","filed":null,"since":"2026-11-01"},
                  {"owner":"agent","project":null,"state":"open"},
                  {"owner":"human","project":"ops","state":"open","filed":"2026-11-30"}],
          "done":[{"owner":"agent","project":"ops","state":"done","filed":"2026-11-30","closed":"2026-11-30","prs":["o/r#1"]},
                  {"owner":"agent","project":"ops","state":"done","filed":null,"since":"2026-11-10","closed":"2026-11-24","prs":["o/r#2"]},
                  {"owner":"agent","project":"ops","state":"done","closed":"2026-11-30","prs":[],"dup":"ops-1"},
                  {"owner":"human","project":"game","state":"done","closed":"2026-11-30","prs":["o/r#3"]}]}"#);
        let doc = js(&obj(board(&b)));
        assert_eq!(
            doc.at("board_projects").to_json(),
            r#"{"-":{"open":1,"filed_today":0,"closed_today":0,"closed_7d":0,"days_left":null},"game":{"open":1,"filed_today":0,"closed_today":0,"closed_7d":0,"days_left":null},"ops":{"open":2,"filed_today":2,"closed_today":1,"closed_7d":2,"days_left":7}}"#
        );
        let open: f64 = match doc.at("board_projects") {
            Value::Obj(kv) => kv.iter().filter_map(|(_, p)| p.at("open").as_f64()).sum(),
            _ => 0.0,
        };
        assert_eq!(Some(open), doc.at("board_agent").as_f64());
        // No row shipped in the window: days_left is null, the counts stay.
        let b = js(
            r#"{"today":"2026-11-30","totals":{"open":1,"agent":1},"rows":[{"owner":"agent","project":"ops","state":"open"}],"done":[{"owner":"agent","project":"ops","state":"done","closed":"2026-11-28","prs":[]}]}"#,
        );
        assert_eq!(
            js(&obj(board(&b))).at("board_projects").at("ops").to_json(),
            r#"{"open":1,"filed_today":0,"closed_today":0,"closed_7d":0,"days_left":null}"#
        );
        // NEGATIVE CONTROL: no `today` (an older notes) leaves the key out, so a reader shows -, never 0.
        let b = js(
            r#"{"totals":{"open":1,"agent":1},"rows":[{"owner":"agent","project":"ops","state":"open"}]}"#,
        );
        assert_eq!(obj(board(&b)), r#"{"board_agent":1}"#);
    }

    #[test]
    fn sprints_is_one_object_per_open_sprint() {
        let b = js(
            r#"{"today":"2026-11-27","totals":{"open":4,"agent":2},"sprints":[
          {"project":"game","version":"v1","committed":5,"done":2,"due":"2026-11-30","opened":"2026-11-25","queued":false,"uncommitted":["gm-9"],"tasks":[]},
          {"project":"web","version":"v2","committed":3,"done":0,"due":"2026-12-10","opened":"2026-12-01","queued":true,"uncommitted":[],"tasks":[]},
          {"project":"ops","version":"v3","committed":1,"done":1,"due":null,"opened":"2026-11-20","queued":false,"uncommitted":[],"tasks":[]}]}"#,
        );
        assert_eq!(
            js(&obj(board(&b))).at("sprints").to_json(),
            r#"[{"project":"game","version":"v1","size":5,"rows_in":1,"rows_out":2,"opened":"2026-11-25","due":"2026-11-30","days_left":3},{"project":"ops","version":"v3","size":1,"rows_in":0,"rows_out":1,"opened":"2026-11-20","due":null,"days_left":null}]"#
        );
        // No `today`, or a due day that is not a plain date, costs only that sprint's days_left: the totals stay.
        let b = js(
            r#"{"totals":{"open":4,"agent":2},"sprints":[{"project":"game","version":"v1","committed":5,"done":2,"due":"2026-11-30T10:00","opened":"2026-11-25","queued":false,"uncommitted":[],"tasks":[]}]}"#,
        );
        let doc = js(&obj(board(&b)));
        assert_eq!(
            [
                doc.at("board_agent"),
                doc.at("sprints").items()[0].at("size"),
                doc.at("sprints").items()[0].at("days_left")
            ]
            .map(Value::to_json),
            ["2", "5", "null"]
        );
        // NEGATIVE CONTROL: a board without sprints leaves the key out: a reader shows -, never 0.
        let b = js(r#"{"today":"2026-11-27","totals":{"open":4,"agent":2}}"#);
        assert_eq!(obj(board(&b)), r#"{"board_agent":2}"#);
    }

    #[test]
    fn the_rooms_hold_is_a_flag_a_gate() {
        let kv = room_fields(&js(r#"{"units_max":5,"held_kind":"pace"}"#));
        let on = |k: &str| kv.iter().find(|(n, _)| n == k).unwrap().1.to_json();
        assert_eq!(
            (on("room_units_max"), on("room_load")),
            ("5".into(), "null".into())
        );
        assert_eq!(
            (on("room_held_pace"), on("room_held_hold")),
            ("1".into(), "0".into())
        );
    }
}
