//! `fleet-bench epics`, and its store op (epics_json, and
//! epic-idle.sh's epics_idle_json). It reads what the pure documents (epics.rs, epic_idle.rs) take, side
//! by side where the reads are independent, and hands it over.
//!
//! - `epics-read --now T [--project P] [--read-cache DIR] [--share DAY] [--idle|--text|--count|--reds B]`:
//!   epics_json's document, or with a view flag its idle-annotated form: the document (`--idle`), the epics
//!   view (`--text`), the `epic_idle_h` line (`--count`: a failed read prints `epic_idle_h=?`, exit 0) or
//!   the RED lines past a bound (`--reds`).

use super::io::{self, Cache};
use super::{conf, reads, review};
use crate::bench::epic_idle::Ask;
use crate::bench::{board, epic_idle, epic_projects, epics, epics_view};
use crate::queue::{epicplans, story::Real};
use crate::stream;
use fleet_base::call::Call;
use fleet_base::json::Value;
use std::collections::HashMap;

const USAGE_EPICS: &str = "usage: fleet-bench epics [--json] [--project P]";

/// One run's reads: the clock it works at and the cache its commands go through.
struct Run<'a> {
    t: i64,
    cache: &'a Cache,
}

fn words(key: &str) -> Vec<String> {
    io::words(&conf::get(key))
}

fn join<T>(h: std::thread::ScopedJoinHandle<'_, T>) -> Result<T, String> {
    h.join().map_err(|_| "a read panicked".to_string())
}

/// The project map's first value, null when there is none to read.
fn project_map() -> Value {
    board::first(&review::map_file()).unwrap_or(Value::Null)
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

/// What `epics_doc` reads at once: the queue's items (None: unreadable), the projects, the epic plans,
/// and with `idle` the board feed, the asks and the moves. Each read is its own thread, so the page
/// waits on the slowest one, not their sum (ar-11452: the moves and plans ran after the scope).
struct Gathered {
    items: Option<Vec<Value>>,
    projects: Vec<Value>,
    plans: Vec<Value>,
    idle: Option<Idle>,
}

fn gather(r: &Run, project: Option<&str>, idle: bool) -> Result<Gathered, String> {
    std::thread::scope(|s| {
        let items = s.spawn(|| all_items(r.cache));
        let errs = stream::errs();
        let projects = s.spawn(move || {
            stream::with_errs(errs, || {
                epic_projects::read(&epic_projects::Reads {
                    projects_cmd: &conf::get("BENCH_PROJECTS_CMD"),
                    roadmap_cmd: &conf::get("BENCH_ROADMAP_CMD"),
                    cache: Some(&r.cache.dir),
                    project,
                })
            })
        });
        let plans = s.spawn(|| epicplans::read(&Real, &crate::planlinks::plan_dirs()));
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
            projects: join(projects)??,
            plans: join(plans)?,
            idle,
        })
    })
}

/// epics_json's document, with each epic's idle fields when `idle`.
fn epics_doc(r: &Run, project: Option<&str>, idle: bool) -> Result<Value, String> {
    let Gathered {
        items,
        projects,
        plans,
        idle: extra,
    } = gather(r, project, idle)?;
    let all = items.clone().unwrap_or_else(|| {
        io::say("epics: the agent queue could not be read");
        Vec::new()
    });
    let mut doc = epics::epics(&epics::Input {
        t: r.t,
        projects: &projects,
        plans: &plans,
        items: &all,
        map: &project_map(),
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

/// The store op of this file; None for an op that is not it.
pub(super) fn op(c: &Call) -> Option<i32> {
    if c.op != "epics-read" {
        return None;
    }
    let count = c.flag("--count").is_some();
    let run = || -> Result<i32, String> {
        let t = fleet_base::call::whole(c, "--now")?;
        let cache = super::ops::cache(c)?;
        let r = Run { t, cache: &cache };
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
            crate::stream::err_line(&format!("fleet-bench: store: {e}"));
            1
        }
    }))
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

/// `fleet-bench epics [--json] [--project P]`: each feature's chain, per project.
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
    #[test]
    fn the_verb_refuses_a_word_it_does_not_take() {
        let words = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(epics_verb(&words(&["--nope"])), 2);
        assert_eq!(
            epics_verb(&words(&["--project"])),
            2,
            "a project needs its name"
        );
    }
}
