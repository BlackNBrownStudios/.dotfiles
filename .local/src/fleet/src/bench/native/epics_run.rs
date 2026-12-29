//! `fleet-bench forecast` and `epics`, and the store ops the bash that remains calls for them (forecast.sh's
//! cmd_forecast, forecast_json, epics_json and epics_sample, and epic-idle.sh's epics_idle_json). Each reads
//! what the pure documents (forecast.rs, epics.rs, epic_idle.rs) take, side by side where the reads are
//! independent, and hands it over; nothing here computes an ETA.
//!
//! - `epics-read --now T [--project P] [--read-cache DIR] [--share DAY] [--idle|--text|--count|--reds B]`:
//!   epics_json's document, or with a view flag its idle-annotated form: the document (`--idle`), the epics
//!   view (`--text`), the `epic_idle_h` line (`--count`: a failed read prints `epic_idle_h=?`, exit 0) or
//!   the RED lines past a bound (`--reds`).
//! - `epics-sample --now T [--read-cache DIR] [--share DAY]`: freezes the epic baselines and writes the
//!   scores this sample owes, and says how many.

use super::io::{self, Cache};
use super::{conf, reads, review};
use crate::bench::epic_idle::Ask;
use crate::bench::{
    board, epic_idle, epic_projects, epics, epics_view, flow, forecast, progress, sample,
    sources_read,
};
use crate::plans;
use crate::queue::{epicplans, story::Real};
use fleet_base::call::Call;
use fleet_base::json::Value;
use std::collections::HashMap;
use std::io::Write;
use std::path::Path;

const USAGE_FORECAST: &str = "usage: fleet-bench forecast [--json] [--queue] [--baseline <label>]";
const USAGE_EPICS: &str = "usage: fleet-bench epics [--json] [--project P]";

/// One run's reads: the clock it works at and the cache its commands go through.
struct Run<'a> {
    t: i64,
    cache: &'a Cache,
}

/// The forecast's own reads, which no section waits on: the live rows, the moved progress rows and the
/// dispatcher's slot count ("" when unknown).
struct Fixed {
    live: Vec<Value>,
    progress: Vec<Value>,
    slots: String,
}

fn words(key: &str) -> Vec<String> {
    io::words(&conf::get(key))
}

fn log() -> progress::Log {
    progress::Log::at(&progress::dir())
}

fn join<T>(h: std::thread::ScopedJoinHandle<'_, T>) -> Result<T, String> {
    h.join().map_err(|_| "a read panicked".to_string())
}

fn real(key: &str) -> Result<f64, String> {
    let v = conf::get(key);
    v.trim()
        .parse()
        .map_err(|_| format!("{key} is {v:?}, not a number"))
}

fn cal() -> Result<sample::Cal, String> {
    Ok(sample::Cal {
        min_n: real("BENCH_CAL_MIN_N")?,
        lo: real("BENCH_CAL_MIN")?,
        hi: real("BENCH_CAL_MAX")?,
    })
}

/// The project map's first value, null when there is none to read.
fn project_map() -> Value {
    board::first(&review::map_file()).unwrap_or(Value::Null)
}

/// queue_slots: how many sessions fleet-dispatch keeps live: BENCH_QUEUE_SLOTS, else the fleet's slot count its
/// last pass published (`room_slots` of the stats: live sessions plus every free run unit, the placed workers' too). "" when unread, not a whole number or zero.
fn queue_slots(cache: &Cache) -> String {
    let set = std::env::var("BENCH_QUEUE_SLOTS")
        .ok()
        .filter(|v| !v.is_empty());
    let n = set.unwrap_or_else(|| {
        let (rc, text) = cache.read(&words("BENCH_DISPATCH_STATS_CMD"));
        let stats = board::values_in(&text, "stats").unwrap_or_default();
        match (rc, stats.first().map(|s| s.at("room_slots"))) {
            (0, Some(Value::Num(n))) if n.fract() == 0.0 => format!("{n}"),
            (0, Some(Value::Str(s))) => s.clone(),
            _ => String::new(),
        }
    });
    let whole = !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
    if whole && n.parse::<u64>().is_ok_and(|n| n > 0) {
        n
    } else {
        String::new()
    }
}

fn fixed(r: &Run) -> Result<Fixed, String> {
    Ok(Fixed {
        live: board::values_in(&reads::live_now(), "live")?,
        progress: board::values_in(&log().pace(), "progress")?,
        slots: queue_slots(r.cache),
    })
}

/// The plan phases the session working `file` has: its own, or for a pointer stub only the canonical
/// plan's phase N, the line numbered N and not the Nth line.
fn session_phases(file: &str) -> Vec<Value> {
    let home = agent_core::session::home().display().to_string();
    let Some((plan, n)) = plans::pointer(file, &home) else {
        return plans::phase_list(file);
    };
    let n = Value::Num(n as f64);
    let hit = |p: &Value| p.at("n") == &n && n.as_f64().is_some_and(|n| n >= 1.0);
    plans::phase_list(&plan)
        .into_iter()
        .find(hit)
        .into_iter()
        .collect()
}

fn open(phases: &[Value]) -> impl Iterator<Item = &Value> {
    phases
        .iter()
        .filter(|p| p.at("state").as_str() == Some("open"))
}

/// live_open_phases: `{session id: its plan's open phase names}` for the live rows that name a plan.
fn live_open_phases(live: &[Value]) -> Value {
    let mut names = Value::obj(Vec::new());
    for row in live {
        let (sid, file) = (row.at("session_id").text(), row.at("plan_file").as_str());
        if let Some(file) = file.filter(|f| !f.is_empty()) {
            let phases = session_phases(file);
            let open = open(&phases).map(|p| p.at("name").clone()).collect();
            names.put(&sid, Value::Arr(open));
        }
    }
    names
}

/// forecast_iphases: `{slug: its plan's open phase count}` for each item that names its plan and carries
/// no `phases:`.
fn iphases(items: &[Value]) -> Value {
    let blank = |v: &Value| matches!(v, Value::Null | Value::Bool(false)) || v.as_str() == Some("");
    let mut out = Value::obj(Vec::new());
    for it in items
        .iter()
        .filter(|i| !blank(i.at("plan")) && blank(i.at("phases")))
    {
        let plan = it.at("plan").text();
        let count = open(&session_phases(&plan)).count();
        out.put(&it.at("slug").text(), Value::Num(count as f64));
    }
    out
}

/// forecast_json's document over the items (None: the agent queue could not be read), with the drain
/// against the last window's flow unless only the items are wanted.
fn forecast_doc(
    r: &Run,
    fx: &Fixed,
    queue: &str,
    items: Option<&[Value]>,
    with_flow: bool,
) -> Result<Value, String> {
    let win = conf::whole("BENCH_WINDOW_H")?;
    let flow = if with_flow {
        let rows = log().all()?;
        let from = (r.t - win * 3600) as f64;
        let mut f = flow::flow(&flow::Log::new(&rows), from, r.t as f64);
        f.retain(|(k, _)| k != "hourly");
        Value::Obj(f)
    } else {
        Value::Null
    };
    let scores = sample::rows(&progress::dir().join("scores.jsonl"))?;
    let text = items.map(|v| v.iter().map(|i| i.to_json() + "\n").collect::<String>());
    forecast::forecast(&forecast::Input {
        t: r.t,
        win: win as f64,
        names: &live_open_phases(&fx.live),
        queue,
        items: text.as_deref(),
        iphases: &iphases(items.unwrap_or_default()),
        slots: &fx.slots,
        flow: &flow,
        pace: &sample::Pace {
            default_min: real("BENCH_DEFAULT_PHASE_MIN")?,
            basis_min: real("BENCH_BASIS_MIN_N")?,
        },
        cal: &cal()?,
        map: &project_map(),
        live: &fx.live,
        progress: &fx.progress,
        scores: &scores,
    })
}

/// epics_read_items: every queue item, done included; None when the queue could not be read.
fn all_items(cache: &Cache) -> Option<Vec<Value>> {
    let (rc, text) = cache.read(&words("BENCH_ALL_ITEMS_CMD"));
    (rc == 0)
        .then(|| board::values_in(&text, "items").ok())
        .flatten()
}

/// The feed of `BENCH_BOARD_CMD` (the first value with a `rows` array, null with none); None when the
/// board could not be read.
fn feed(cache: &Cache) -> Option<Value> {
    let (rc, text) = cache.read(&words("BENCH_BOARD_CMD"));
    let all = board::values_in(&text, "board").ok().filter(|_| rc == 0)?;
    Some(
        all.into_iter()
            .find(|v| matches!(v.at("rows"), Value::Arr(_)))
            .unwrap_or(Value::Null),
    )
}

/// The board feed, the asks and the chain record's moves the idle annotation reads, each None when
/// unreadable.
type Idle = (
    Option<Value>,
    Option<HashMap<String, Ask>>,
    Option<epic_idle::Moves>,
);

/// What `epics_doc` reads at once: the queue's items (None: unreadable), the forecast's fixed reads
/// when the progress log has rows, the projects, the epic plans, the epic scores and baselines, and
/// with `idle` the board feed, the asks and the moves. Each read is its own thread, so the page
/// waits on the slowest one, not their sum (ar-11452: the moves and plans ran after the scope).
struct Gathered {
    items: Option<Vec<Value>>,
    fx: Option<Fixed>,
    projects: Vec<Value>,
    plans: Vec<Value>,
    scores: Result<String, String>,
    base: String,
    idle: Option<Idle>,
}

fn gather(r: &Run, project: Option<&str>, idle: bool) -> Result<Gathered, String> {
    let has = log().has();
    std::thread::scope(|s| {
        let items = s.spawn(|| all_items(r.cache));
        let fx = s.spawn(|| has.then(|| fixed(r)).transpose());
        let projects = s.spawn(|| {
            epic_projects::read(&epic_projects::Reads {
                projects_cmd: &conf::get("BENCH_PROJECTS_CMD"),
                roadmap_cmd: &conf::get("BENCH_ROADMAP_CMD"),
                cache: Some(&r.cache.dir),
                project,
            })
        });
        let plans = s.spawn(|| epicplans::read(&Real, &crate::planlinks::plan_dirs()));
        let scores = s.spawn(|| epics::read_scores(&conf::outcomes_dir()?));
        let base = s.spawn(|| epics::read_baselines(&progress::dir().join("epic-baselines.jsonl")));
        let extra = idle.then(|| {
            let feed = s.spawn(|| feed(r.cache));
            let asks = s.spawn(|| {
                let (rc, text) = r.cache.read(&words("BENCH_ASKS_ALL_CMD"));
                (rc == 0).then(|| epic_idle::asks(&text))
            });
            let moves = s.spawn(|| epic_idle::moves(&reads::ingest_path(r.cache)));
            (feed, asks, moves)
        });
        let idle = extra
            .map(|(f, a, m)| Ok::<_, String>((join(f)?, join(a)?, join(m)?)))
            .transpose()?;
        Ok(Gathered {
            items: join(items)?,
            fx: join(fx)?.unwrap_or_else(|e| {
                io::say(&format!("epics: the forecast could not be read: {e}"));
                None
            }),
            projects: join(projects)??,
            plans: join(plans)?,
            scores: join(scores)?,
            base: join(base)?,
            idle,
        })
    })
}

/// epics_json's document, with each epic's idle fields when `idle`.
fn epics_doc(r: &Run, project: Option<&str>, idle: bool) -> Result<Value, String> {
    let Gathered {
        items,
        fx,
        projects,
        plans,
        scores,
        base,
        idle: extra,
    } = gather(r, project, idle)?;
    let all = items.clone().unwrap_or_else(|| {
        io::say("epics: the agent queue could not be read");
        Vec::new()
    });
    let open: Vec<Value> = all
        .iter()
        .filter(|i| i.at("state").as_str() != Some("done"))
        .cloned()
        .collect();
    let fc = fx
        .and_then(|fx| forecast_doc(r, &fx, "", Some(&open), false).ok())
        .map_or(Value::Null, |d| d.at("items").clone());
    let scores = scores?;
    let acc = sample::accuracy(&board::values_in(&scores, "epic scores")?, &cal()?)?;
    let mine = board::values_in(&epics::of_project(&scores, project), "epic scores")?;
    let base = board::values_in(&epics::of_project(&base, project), "baselines")?;
    let mut doc = epics::epics(&epics::Input {
        t: r.t,
        projects: &projects,
        plans: &plans,
        items: &all,
        fc: &fc,
        map: &project_map(),
        base: &base,
        scores: &mine,
        acc: &acc,
    });
    if let Some((feed, asks, moves)) = extra {
        epic_idle::annotate(
            &mut doc,
            &epic_idle::Inputs {
                t: r.t,
                items,
                feed,
                asks,
                moves,
            },
        );
    }
    Ok(doc)
}

/// epics_sample: the baselines to freeze and the scores owed at `r.t`, written to their stores.
fn epics_sample(r: &Run) -> Result<(), String> {
    let doc = epics_doc(r, None, false)?;
    let (frozen, scored) = (
        forecast::epic_freeze(&doc, r.t)?,
        forecast::epic_score(&doc, r.t)?,
    );
    let append = |path: &Path, text: &str| -> Result<(), String> {
        let open = |p: &Path| {
            std::fs::create_dir_all(p.parent().unwrap_or(p))?;
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(p)
        };
        let err = |e: std::io::Error| format!("{}: {e}", path.display());
        open(path)
            .and_then(|mut f| f.write_all(text.as_bytes()))
            .map_err(err)
    };
    let lines = |vs: &[Value]| vs.iter().map(|v| v.to_json() + "\n").collect::<String>();
    append(
        &progress::dir().join("epic-baselines.jsonl"),
        &lines(&frozen),
    )?;
    let outcomes_dir = conf::outcomes_dir()?;
    for (project, rows) in forecast::score_files(&scored) {
        append(
            &outcomes_dir
                .join(&project)
                .join("epics")
                .join("scores.jsonl"),
            &rows,
        )?;
    }
    io::say(&format!(
        "epics: {} baselines frozen, {} scored",
        frozen.len(),
        scored.len()
    ));
    Ok(())
}

/// The store ops of this file; None for an op that is not one.
pub(super) fn op(c: &Call) -> Option<i32> {
    let sample = c.op == "epics-sample";
    if !sample && c.op != "epics-read" {
        return None;
    }
    let count = c.flag("--count").is_some();
    let run = || -> Result<i32, String> {
        let t = fleet_base::call::whole(c, "--now")?;
        let cache = super::ops::cache(c)?;
        let r = Run { t, cache: &cache };
        if sample {
            return epics_sample(&r).map(|()| 0);
        }
        let reds = c.flag("--reds");
        let idle = ["--idle", "--text", "--count"]
            .iter()
            .any(|f| c.flag(f).is_some())
            || reds.is_some();
        let doc = epics_doc(&r, c.flag("--project"), idle)?;
        let out = match reds {
            _ if count => epic_idle::chain_line(&doc),
            _ if c.flag("--text").is_some() => epics_view::text(&doc),
            Some(b) => epic_idle::reds(
                &doc,
                b.parse().map_err(|_| "--reds is a number".to_string())?,
            ),
            None => doc.to_json() + "\n",
        };
        io::out(&out);
        Ok(0)
    };
    Some(run().unwrap_or_else(|e| match count {
        true => {
            io::out("epic_idle_h=?\n");
            0
        }
        false => {
            eprintln!("fleet-bench: store: {e}");
            1
        }
    }))
}

/// `fleet-bench forecast [--json] [--queue] [--baseline <label>]`: when the live work should be done,
/// and in what order. `--baseline` freezes it into forecasts.jsonl, queue included, for vs to compare.
pub fn forecast_verb(args: &[String]) -> i32 {
    let (mut json, mut with_queue, mut label) = (false, false, String::new());
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => json = true,
            "--queue" => with_queue = true,
            "--baseline" => match it.next().filter(|l| !l.is_empty()) {
                Some(l) => (label, with_queue) = (l.clone(), true),
                None => return usage("--baseline needs a label"),
            },
            _ => return usage(USAGE_FORECAST),
        }
    }
    run(|| forecast_run(json, with_queue, &label))
}

fn usage(msg: &str) -> i32 {
    io::say(msg);
    2
}

fn run(f: impl FnOnce() -> Result<i32, String>) -> i32 {
    f().unwrap_or_else(|e| {
        io::say(&format!("store: {e}"));
        1
    })
}

fn forecast_run(json: bool, with_queue: bool, label: &str) -> Result<i32, String> {
    if !log().has() {
        io::say("no samples yet: run fleet-bench sample");
        return Ok(1);
    }
    let cache = Cache::open()?;
    let r = Run {
        t: io::now(),
        cache: &cache,
    };
    let queue = if with_queue {
        sources_read::ok_text(&words("BENCH_QUEUE_CMD")).unwrap_or_else(|| {
            io::say("the dispatch queue could not be read; forecast without it");
            String::new()
        })
    } else {
        String::new()
    };
    let (rc, text) = cache.read(&words("BENCH_ITEMS_CMD"));
    let items = (rc == 0)
        .then(|| board::values_in(&text, "items"))
        .transpose()?;
    if items.is_none() {
        io::say("the agent queue could not be read; forecast without its items");
    }
    let fc = forecast_doc(&r, &fixed(&r)?, &queue, items.as_deref(), true)?;
    let placed = items.as_ref().is_some_and(|i| !i.is_empty());
    if placed && fc.at("items").at("slots_known") == &Value::Bool(false) {
        io::say("the dispatcher's slot count is unread, zero or stale (stats drops the last pass's headroom after 45 min); placing queue items on 1 slot");
    }
    if !label.is_empty() {
        let file = progress::dir().join("forecasts.jsonl");
        let mut row = Value::obj(vec![("label", Value::Str(label.into()))]);
        if let Value::Obj(kv) = &fc {
            kv.iter().for_each(|(k, v)| row.put(k, v.clone()));
        }
        std::fs::create_dir_all(progress::dir()).map_err(|e| e.to_string())?;
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&file);
        f.as_mut()
            .map(|f| f.write_all((row.to_json() + "\n").as_bytes()))
            .map_err(|e| format!("{}: {e}", file.display()))?
            .map_err(|e| format!("{}: {e}", file.display()))?;
        io::say(&format!("baseline {label} frozen in {}", file.display()));
    }
    io::out(&if json {
        fc.to_json() + "\n"
    } else {
        forecast::text(&fc)?
    });
    Ok(0)
}

/// `fleet-bench epics [--json] [--project P]`: each feature's chain and ETA, per project.
pub fn epics_verb(args: &[String]) -> i32 {
    let (mut json, mut project) = (false, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => json = true,
            "--project" => match it.next().filter(|p| !p.is_empty()) {
                Some(p) => project = Some(p.as_str()),
                None => return usage("--project needs a name"),
            },
            _ => return usage(USAGE_EPICS),
        }
    }
    run(|| {
        let cache = Cache::open()?;
        let doc = epics_doc(
            &Run {
                t: io::now(),
                cache: &cache,
            },
            project,
            true,
        )?;
        io::out(&if json {
            doc.to_json() + "\n"
        } else {
            epics_view::text(&doc)
        });
        Ok(0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};
    use std::path::Path;

    fn num(n: i64) -> Value {
        Value::Num(n as f64)
    }

    #[test]
    fn a_plans_open_phases_name_each_live_session_and_count_for_each_item() {
        let sc = Scratch::new("epics-run-phases");
        let plan = sc.0.join("p.md");
        write(
            &plan,
            "# p\n\n## Phases\n\n- [x] one\n- [ ] two\n- [ ] three\n",
        );
        let file = plan.to_str().unwrap();
        let live = [
            Value::obj(vec![
                ("session_id", Value::Str("s1".into())),
                ("plan_file", Value::Str(file.into())),
            ]),
            Value::obj(vec![("session_id", Value::Str("s2".into()))]),
        ];
        let names = live_open_phases(&live);
        assert_eq!(names.at("s1").to_json(), r#"["two","three"]"#);
        assert!(names.at("s2").as_str().is_none() && names.at("s2").to_json() == "null");
        let items = [
            Value::obj(vec![
                ("slug", Value::Str("i1".into())),
                ("plan", Value::Str(file.into())),
            ]),
            Value::obj(vec![
                ("slug", Value::Str("i2".into())),
                ("plan", Value::Str(file.into())),
                ("phases", Value::Str("2".into())),
            ]),
        ];
        let counts = iphases(&items);
        assert_eq!(counts.at("i1"), &num(2));
        assert_eq!(
            counts.at("i2").to_json(),
            "null",
            "an item with its own phases has none read"
        );
    }

    #[test]
    fn a_pointer_stub_reads_only_the_canonical_plans_phase_it_names() {
        let sc = Scratch::new("epics-run-stub");
        let (plan, stub) = (sc.0.join("my-plan.md"), sc.0.join("stub.md"));
        write(
            &plan,
            "## Phases\n\n- [x] 1. One (#1)\n- [ ] 1b. Follow-up\n- [ ] 2. Two\n",
        );
        write(&stub, &format!("Phase 2 of {}\n", plan.display()));
        let names = |f: &Path| -> Vec<String> {
            session_phases(f.to_str().unwrap())
                .iter()
                .map(|p| p.at("name").text())
                .collect()
        };
        assert_eq!(names(&stub), ["2. Two"]);
        assert_eq!(
            names(&plan).len(),
            3,
            "a plan with its own checklist reads all of it"
        );
    }

    #[test]
    fn the_verbs_refuse_a_word_they_do_not_take() {
        let words = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(forecast_verb(&words(&["--nope"])), 2);
        assert_eq!(
            forecast_verb(&words(&["--baseline"])),
            2,
            "a baseline needs its label"
        );
        assert_eq!(
            epics_verb(&words(&["--project"])),
            2,
            "a project needs its name"
        );
    }
}
