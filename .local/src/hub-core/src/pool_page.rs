//! One runner pool's page on both surfaces (`#infra/pools/<pool>`): its Pools row as labelled
//! parts, the machines running its jobs, the CI jobs
//! waiting for it, and its running and waiting over the last `DAYS` days. hub-core reads it;
//! agent-web and the TUI only draw it, as they draw a machine's page (`machine_page`).
//!
//! | part    | series                                                                          |
//! |---------|---------------------------------------------------------------------------------|
//! | history | `cc:pool_{busy,waiting}{pool}`: its own jobs running and the jobs waiting; the local gates (`gates`, once `unity-local`) count `cc:host_local_gate` and have no waiting series, as `machines::pools` counts them |

use crate::display::fmt::counted;
use serde::Serialize;

use crate::ci::Queued;
use crate::display::fmt::{age, dur_secs};
use crate::host_history::{self, Hours, BUCKET, DAYS, STEP};
use crate::infra::Infra;
use crate::links::Link;
use crate::machines::{Machine, Pool, LOCAL_POOL, LOCAL_POOL_OLD};
use crate::prom::{self, Series};
use crate::session_page::Part;

/// What the page says for a name the Pools table does not have.
pub const NO_POOL: &str = "no pool named";
/// The Grafana board a pool's link opens, by its uid.
pub const BOARD: &str = "kb-ci-runners";

/// A day's pass rate under this is a warning, the cutoff the Pools table colours by.
pub const PASS_WARN: f64 = 0.9;

/// One hour of a pool's history: the mean of its running samples, the most jobs waiting.
#[derive(Serialize, Debug, PartialEq, Clone, Default)]
pub struct PoolHour {
    /// Unix seconds the hour starts.
    pub at: u64,
    pub running: Option<f64>,
    pub waiting: Option<f64>,
}

/// A pool's last `DAYS` days, one `PoolHour` per `BUCKET`.
#[derive(Serialize, Debug, PartialEq, Clone, Default)]
pub struct PoolHistory {
    pub pool: String,
    pub from: u64,
    pub to: u64,
    pub step: u64,
    pub bucket: u64,
    /// Oldest first.
    pub hours: Vec<PoolHour>,
    /// How many running samples it gave: 0 is a pool with no reading in the window.
    pub readings: usize,
    /// `<part>: <why>` for each series that could not be read; the rest still show.
    pub errors: Vec<String>,
}

/// One pool's page.
#[derive(Serialize, Debug, Clone, Default)]
pub struct PoolPage {
    pub pool: String,
    /// When it was read, unix seconds.
    pub at: u64,
    /// The header line: `unity, 1 running, 2 free, 2 waiting`.
    pub head: String,
    pub parts: Vec<Part>,
    /// The machines running its jobs, in the Machines table's order.
    pub machines: Vec<Machine>,
    /// The CI jobs waiting for it, as the queued table has them.
    pub waiting: Vec<Queued>,
    pub history: Option<PoolHistory>,
    /// `<part>: <why>` for each part that could not be read; the rest still show.
    pub errors: Vec<String>,
}

/// The job kind `name` names, as the Job kinds table has it; the local gates' old name
/// (`unity-local`) still finds them.
pub fn find<'a>(infra: &'a Infra, name: &str) -> Result<&'a Pool, String> {
    let want = if name == LOCAL_POOL_OLD {
        LOCAL_POOL
    } else {
        name
    };
    infra
        .pools
        .iter()
        .find(|p| p.pool == want)
        .ok_or_else(|| format!("{NO_POOL} {name}"))
}

/// Read the page; the one error is a name no pool has. The pool comes from `infra`, its history
/// from Prometheus.
pub fn read(infra: &Infra, name: &str, now: u64) -> Result<PoolPage, String> {
    let p = find(infra, name)?;
    Ok(build(infra, p, history(&p.pool, now), now))
}

/// The page from what was read: pure, for the tests.
pub fn build(infra: &Infra, p: &Pool, history: Result<PoolHistory, String>, now: u64) -> PoolPage {
    let mut errors = vec![];
    let history = history
        .map(|mut h| {
            errors.append(&mut h.errors);
            h
        })
        .map_err(|e| errors.push(format!("history: {e}")))
        .ok();
    let machines: Vec<Machine> = infra
        .machines
        .iter()
        .filter(|m| p.hosts().any(|h| h == m.host))
        .cloned()
        .collect();
    let waiting: Vec<Queued> = infra
        .ci
        .queue
        .iter()
        .filter(|q| q.pool == p.pool)
        .cloned()
        .collect();
    let n = |v: Option<f64>| v.map_or("?".into(), |x| format!("{x:.0}"));
    PoolPage {
        pool: p.pool.clone(),
        at: now,
        head: format!(
            "{}, {} running, {} waiting",
            p.pool,
            n(p.running),
            n(p.waiting)
        ),
        parts: parts(infra, p, &waiting),
        machines,
        waiting,
        history,
        errors,
    }
}

/// Its row as labelled parts: Running, Waiting, Last 24h, Usual run, Grafana.
fn parts(infra: &Infra, p: &Pool, waiting: &[Queued]) -> Vec<Part> {
    let n = |v: f64| format!("{v:.0}");
    let mut out = vec![];
    // Its own jobs running, on the machines that run them.
    let mut running = match p.running {
        Some(r) => format!("{} running", n(r)),
        None => "no job reading".into(),
    };
    let hosts = p.machines.len();
    running = format!("{running}, on {}", counted(hosts, "machine"));
    // No reading at all is the warning; 0 running is a kind with nothing to do.
    if p.off() {
        running = "off: no runner of it can start".into();
    }
    out.push(Part::new("Running", running).warn(p.running.is_none()));
    let stuck = waiting.iter().filter(|q| q.stuck).count();
    let wait = match p.waiting {
        Some(w) if w > 0.0 => {
            let mut t = counted(w.ceil() as usize, "job");
            if let Some(o) = p.oldest.filter(|o| *o > 0.0) {
                t = format!("{t}, the oldest {}", age(o as i64));
            }
            if stuck > 0 {
                t = format!("{t}; {stuck} no online runner can take");
            }
            if p.off() {
                t = format!("{t}; the pool is off, so none start");
            }
            t
        }
        Some(_) => "none".into(),
        None => crate::reading::NO_DATA.into(),
    };
    out.push(Part::new("Waiting", wait).warn(stuck > 0));
    for (d, w) in [(p.done_1h, "Last 1h"), (p.done_5h, "Last 5h")] {
        if let Some(d) = d {
            out.push(Part::new(w, format!("{} done", n(d))));
        }
    }
    if p.done.is_some() || p.pass.is_some() {
        let mut t = p.done.map_or("? done".into(), |d| format!("{} done", n(d)));
        if let Some(r) = p.pass {
            t = format!("{t}, {:.0}% passed", r * 100.0);
        }
        out.push(Part::new("Last 24h", t).warn(p.pass.is_some_and(|r| r < PASS_WARN)));
    }
    if let Some(u) = p.usual {
        out.push(Part::new(
            "Usual run",
            format!("{}, the median of its last 24h", dur_secs(u)),
        ));
    }
    if let Some(g) = infra.grafana.as_deref() {
        out.push(
            Part::new("Grafana", "the CI runners board").link(Link::Url(format!("{g}/d/{BOARD}"))),
        );
    }
    out
}

/// The running and waiting queries for `pool`: its `cc:pool_*` series, or the local gates
/// counted from the gate series, with no waiting query: no series counts a waiting gate.
fn queries(pool: &str) -> Result<(String, Option<String>), String> {
    if pool == LOCAL_POOL {
        return Ok(("count(cc:host_local_gate) or vector(0)".into(), None));
    }
    if !host_history::valid_host(pool) {
        return Err(format!("{pool:?} is not a pool name"));
    }
    let q = |rule: &str| format!(r#"max(cc:pool_{rule}{{pool="{pool}"}})"#);
    Ok((q("busy"), Some(q("waiting"))))
}

/// Ask Prometheus for a pool's last `DAYS` days. A series that fails is an error line; the rest
/// still read.
pub fn history(pool: &str, now: u64) -> Result<PoolHistory, String> {
    let (running_q, waiting_q) = queries(pool)?;
    let base = prom::base()?;
    let from = now.saturating_sub(DAYS * 86_400);
    // The two are independent, so they are asked at once: the page waits for the slowest.
    let (running, waiting) = std::thread::scope(|sc| {
        let ask = |q: String| sc.spawn(|| host_history::range(&base, q, from, now));
        let join = |h: std::thread::ScopedJoinHandle<'_, Result<Vec<Series>, String>>| {
            h.join().unwrap_or_else(|_| Err("the read panicked".into()))
        };
        let w = waiting_q.map(ask);
        let r = join(ask(running_q));
        (r, w.map(join))
    });
    let mut errors = vec![];
    let mut part = |name: &str, r: Result<Vec<Series>, String>| {
        r.unwrap_or_else(|e| {
            errors.push(format!("{name}: {e}"));
            vec![]
        })
    };
    let running = part("running", running);
    let waiting = waiting.map_or_else(Vec::new, |w| part("waiting", w));
    let mut h = fold(pool, &running, &waiting, from, now);
    h.errors = errors;
    Ok(h)
}

/// The hours from the two series: pure, for the tests.
pub fn fold(pool: &str, running: &[Series], waiting: &[Series], from: u64, to: u64) -> PoolHistory {
    let span = Hours::new(from, to);
    let (r, w) = (span.fold(running), span.fold(waiting));
    let hours = (0..span.n)
        .map(|i| PoolHour {
            at: span.at(i),
            running: r[i].mean(),
            waiting: w[i].most(),
        })
        .collect();
    PoolHistory {
        pool: pool.to_string(),
        from,
        to,
        step: STEP,
        bucket: BUCKET,
        hours,
        readings: r.iter().map(|e| e.n as usize).sum(),
        errors: vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machines::build as machines;
    use crate::machines::tests::fleet;
    use crate::table::{Row, View};
    use std::collections::BTreeMap;

    fn infra() -> Infra {
        let mut i = fleet();
        i.grafana = Some("https://grafana.example".into());
        i.ci = crate::ci::build(&i);
        i.ci.queue = vec![
            Queued {
                job: "Tests".into(),
                pool: "unity".into(),
                stuck: true,
                ..Default::default()
            },
            Queued {
                job: "build".into(),
                pool: "macos".into(),
                ..Default::default()
            },
        ];
        (i.machines, i.pools) = machines(&i);
        i
    }

    fn page(i: &Infra, name: &str) -> PoolPage {
        build(
            i,
            find(i, name).unwrap(),
            Err("prometheus down".into()),
            1000,
        )
    }

    fn part<'a>(p: &'a PoolPage, label: &str) -> Option<&'a Part> {
        p.parts.iter().find(|x| x.label == label)
    }

    #[test]
    fn an_unknown_name_is_no_pool() {
        assert_eq!(find(&infra(), "nope").unwrap_err(), "no pool named nope");
    }

    #[test]
    fn the_page_reads_its_row_machines_and_waiting_jobs() {
        let p = page(&infra(), "unity");
        assert_eq!(p.head, "unity, 1 running, 2 waiting");
        assert_eq!(part(&p, "Running").unwrap().text, "1 running, on 1 machine");
        let w = part(&p, "Waiting").unwrap();
        assert_eq!(
            w.text,
            "2 jobs, the oldest 15m; 1 no online runner can take"
        );
        assert!(w.warn);
        let hosts: Vec<&str> = p.machines.iter().map(|m| m.host.as_str()).collect();
        assert_eq!(hosts, ["workstation"]);
        let jobs: Vec<&str> = p.waiting.iter().map(|q| q.job.as_str()).collect();
        assert_eq!(jobs, ["Tests"]);
        assert_eq!(
            p.machines[0].link("machine"),
            Some(Link::to(crate::links::Kind::Machine, "workstation"))
        );
        let g = part(&p, "Grafana").unwrap();
        assert_eq!(
            g.link,
            Some(Link::Url("https://grafana.example/d/kb-ci-runners".into()))
        );
        assert_eq!(p.errors, ["history: prometheus down"]);
    }

    #[test]
    fn the_page_says_how_long_a_job_of_the_pool_usually_runs() {
        let p = page(&infra(), "unity");
        assert_eq!(
            part(&p, "Usual run").unwrap().text,
            "7m, the median of its last 24h"
        );
        // A pool the exporter has no median for says nothing, never 0s.
        assert!(part(&page(&infra(), "macos"), "Usual run").is_none());
    }

    #[test]
    fn the_local_gates_page_has_its_machines_and_day() {
        let p = page(&infra(), LOCAL_POOL);
        // No gate running: no machine runs its jobs now.
        assert!(p.machines.is_empty());
        let mut i = infra();
        let gate = serde_json::json!({"__name__": "cc:host_local_gate", "host": "cachyos-x8664-main", "v": "60"});
        i.instant
            .insert("gates", crate::machines::tests::series(vec![gate]));
        (i.machines, i.pools) = machines(&i);
        let p = page(&i, LOCAL_POOL);
        let hosts: Vec<&str> = p.machines.iter().map(|m| m.host.as_str()).collect();
        assert_eq!(hosts, ["workstation"]);
        assert_eq!(part(&p, "Last 24h").unwrap().text, "4 done, 50% passed");
        assert!(p.waiting.is_empty());
    }

    #[test]
    fn a_pool_that_is_off_says_so_beside_its_waiting_jobs() {
        let i = infra();
        let p = Pool {
            pool: "unity-build".into(),
            running: Some(0.0),
            slots: Some(0.0),
            waiting: Some(19.0),
            ..Default::default()
        };
        let ps = parts(&i, &p, &[]);
        assert_eq!(ps[0].text, "off: no runner of it can start");
        assert_eq!(ps[1].text, "19 jobs; the pool is off, so none start");
    }

    #[test]
    fn running_warns_only_with_no_reading_never_on_zero_running() {
        let i = infra();
        let slots = |running| {
            let p = Pool {
                pool: "heavy".into(),
                running,
                ..Default::default()
            };
            parts(&i, &p, &[]).remove(0)
        };
        // Nothing of the kind to run: 0 running, and nothing wrong with it.
        let busy_elsewhere = slots(Some(0.0));
        assert_eq!(busy_elsewhere.text, "0 running, on 0 machines");
        assert!(!busy_elsewhere.warn);
        assert_eq!(slots(Some(2.0)).text, "2 running, on 0 machines");
        let none = slots(None);
        assert_eq!(none.text, "no job reading, on 0 machines");
        assert!(none.warn);
    }

    #[test]
    fn a_bad_pool_name_is_never_queried() {
        assert!(queries("unity\"} or vector(1)").is_err());
        let (running, waiting) = queries("unity").unwrap();
        assert_eq!(running, r#"max(cc:pool_busy{pool="unity"})"#);
        assert_eq!(
            waiting.as_deref(),
            Some(r#"max(cc:pool_waiting{pool="unity"})"#)
        );
        let (running, waiting) = queries(LOCAL_POOL).unwrap();
        assert_eq!(running, "count(cc:host_local_gate) or vector(0)");
        assert_eq!(waiting, None, "no series counts a waiting gate");
    }

    fn range(points: &[(u64, f64)]) -> Series {
        Series {
            labels: BTreeMap::new(),
            value: None,
            points: points.iter().map(|(t, v)| (*t as f64, *v)).collect(),
        }
    }

    #[test]
    fn hours_are_the_means_of_running_and_the_most_waiting() {
        let from = 1_794_355_200;
        let h = fold(
            "unity",
            &[range(&[(from, 1.0), (from + STEP, 3.0)])],
            &[range(&[
                (from, 1.0),
                (from + STEP, 5.0),
                (from + BUCKET, 0.0),
            ])],
            from,
            from + 2 * BUCKET,
        );
        assert_eq!(h.hours.len(), 2);
        assert_eq!(
            h.hours[0],
            PoolHour {
                at: from,
                running: Some(2.0),
                waiting: Some(5.0),
            }
        );
        // An hour with no running sample is no reading, not zero.
        assert_eq!((h.hours[1].running, h.hours[1].waiting), (None, Some(0.0)));
        assert_eq!(h.readings, 2);
    }

    #[test]
    fn the_machines_table_on_the_page_keeps_its_links() {
        let p = page(&infra(), "unity");
        let (_, s) = View::new::<Machine>("", "", "", "").summary(&p.machines);
        assert_eq!(s.links[0]["machine"], "#infra/machines/workstation");
    }
}
