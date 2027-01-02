//! One machine's page on both surfaces (`#infra/machines/<host>`): its Machines row as labelled
//! parts, its fixed runners and the CI job pods on it by kind, the CI jobs running there, its last `DAYS` days
//! and downtime (`host_history`), the CI jobs that ran there (the jobs archive), the alerts that
//! name it and its Grafana board. hub-core reads it; agent-web and the TUI only draw it.

use std::cmp::Reverse;
use std::collections::HashSet;

use chrono::{Local, TimeZone};
use serde::Serialize;

use crate::alerts::Alert;
use crate::ci::Slot;
use crate::display::Shown;
use crate::host_history::{self, HostHistory};
use crate::host_now::{self, HostNow};
use crate::infra::{self, Infra};
use crate::job_archive::JobArchive;
use crate::links::{Kind, Link};
use crate::machines::Machine;
use crate::run_detail;
use crate::session_page::Part;
use crate::table::{Row, Sum, Val};
use crate::workload::{self, HostSpace};

/// What the page says for a name the Machines table does not have.
pub const NO_MACHINE: &str = "no machine named";
/// The Grafana board one machine's link opens, by its uid; `var-host` picks the machine.
pub const BOARD: &str = "kb-fleet";
/// The most recent CI jobs the page lists.
pub const RECENT: usize = 50;
/// Bytes in a GiB, the divisor both machine tables print memory and disk in.
pub(crate) const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

/// One fixed runner on the machine, one kind of CI job pod placed on it (`JobPod::kind`, the
/// scale set or ScaledJob), or one class of the rest of the machine (`workload`: apps, agents,
/// docker, other, free). No series gives one runner or pod's real use (hc-1127), so a pod row
/// says what its pods request and a runner row says no cores; the node's real use is the Space
/// part.
#[derive(Serialize, Debug, PartialEq, Clone, Default)]
pub struct SlotUse {
    /// The runner's name, the pod kind, or a class of its split (`workload`).
    pub slot: String,
    /// A runner as `ci::runners_now` says it (busy, idle or off); a pod kind `busy` while one of
    /// its pods runs a job, `starting` while placed and not yet running, `reserved` for a
    /// reservation pod (`JobPod::reserved`).
    #[serde(rename = "now")]
    pub state: String,
    /// A runner's job, or how many pods of the kind: `3 pods`.
    pub job: String,
    /// The cores and bytes the kind's pods request there, or a class uses.
    pub cores: Option<f64>,
    pub mem: Option<f64>,
}

/// `0`, `2.8`, `140`: a reading as the slots table and the Space line say it. Halves round up,
/// as the web's `toFixed` and `Math.round` do (Rust's `{:.0}` rounds a tie to even).
pub(crate) fn short(v: f64) -> String {
    if v == 0.0 {
        "0".into()
    } else if v < 100.0 {
        format!("{:.1}", (v * 10.0).round() / 10.0)
    } else {
        whole(v)
    }
}

/// A whole number, a half rounded up: `12.5` is `13` on both surfaces.
pub(crate) fn whole(v: f64) -> String {
    format!("{:.0}", v.round())
}

/// `ws-unity-2` before `ws-unity-10`: a name's trailing number sorts as a number.
fn natural(name: &str) -> (&str, u64) {
    let head = name.trim_end_matches(|c: char| c.is_ascii_digit());
    (head, name[head.len()..].parse().unwrap_or(0))
}

impl SlotUse {
    /// Its cores, empty where it has none.
    pub fn cores_text(&self) -> String {
        self.cores.map(short).unwrap_or_default()
    }
    /// Its memory, empty where it has none.
    pub fn mem_text(&self) -> String {
        self.mem
            .map(|m| format!("{}G", short(m / GIB)))
            .unwrap_or_default()
    }
}

/// The slots table on both surfaces: each fixed runner by name, the job pods by kind, then the
/// rest of the machine by class.
impl Row for SlotUse {
    const COLUMNS: &'static [&'static str] = &["slot", "now", "job", "cores", "mem"];
    const STATES: &'static [&'static str] = &["all", "busy", "idle", "starting", "reserved", "off"];
    const FACETS: &'static [&'static str] = &["now"];
    const KEY: &'static [&'static str] = &["slot"];
    const SUMS: &'static [(&'static str, Sum)] = &[("cores", Sum::Count), ("mem", Sum::Bytes)];
    const HIDE_EMPTY: bool = true;
    const LEAD: &'static str = "slot";
    const GLANCE: &'static [&'static str] = &["now", "cores", "mem"];

    fn val(&self, col: &str) -> Val {
        let text = Val::word;
        match col {
            "slot" => text(&self.slot),
            "now" => text(&self.state),
            "job" => text(&self.job),
            "cores" => self.cores.into(),
            "mem" => self.mem.into(),
            _ => Val::None,
        }
    }
    fn in_state(&self, s: &str) -> bool {
        self.state == s
    }
}

/// One CI job that ran there, from the jobs archive.
#[derive(Serialize, Debug, PartialEq, Clone, Default)]
pub struct RecentJob {
    /// GitHub's job id: one job in two archive records is one row.
    #[serde(skip)]
    pub id: u64,
    pub run_id: u64,
    pub repo: String,
    pub job: String,
    pub runner: String,
    /// `success`, `failure`, `cancelled`, or empty while it runs.
    #[serde(rename = "conclusion")]
    pub result: String,
    pub started: Option<i64>,
    pub took: Option<i64>,
    pub url: Option<String>,
}

/// The recent CI jobs table on both surfaces, newest first.
impl Row for RecentJob {
    const COLUMNS: &'static [&'static str] =
        &["started", "repo", "job", "runner", "conclusion", "took"];
    const STATES: &'static [&'static str] = &["all", "failure", "success"];
    const FACETS: &'static [&'static str] = &["repo", "runner", "conclusion"];
    const KEY: &'static [&'static str] = &["started", "repo", "job", "runner"];
    const SUMS: &'static [(&'static str, Sum)] = &[("took", Sum::Secs)];
    const LEAD: &'static str = "job";
    const GLANCE: &'static [&'static str] = &["conclusion", "took"];
    const STATUS: &'static str = "conclusion";

    fn val(&self, col: &str) -> Val {
        let text = Val::word;
        match col {
            "started" => self.started.map(|t| t as f64).into(),
            "repo" => text(&self.repo),
            "job" => text(&self.job),
            "runner" => text(&self.runner),
            "conclusion" => text(&self.result),
            "took" => self.took.map(|t| t as f64).into(),
            _ => Val::None,
        }
    }
    fn in_state(&self, s: &str) -> bool {
        self.result == s
    }
    fn link(&self, col: &str) -> Option<Link> {
        match col {
            "job" => self.url.clone().map(Link::Url),
            _ => Some(Link::to(Kind::CiRun, self.run_id.to_string())),
        }
    }
}

/// One machine's page.
#[derive(Serialize, Debug, Clone, Default)]
pub struct MachinePage {
    pub host: String,
    /// When it was read, unix seconds.
    pub at: u64,
    /// Every name it goes by, its Prometheus host first: the history and alerts match on these.
    pub names: Vec<String>,
    /// The header line: `workstation, local, up`.
    pub head: Shown,
    pub machine: Machine,
    pub parts: Vec<Part>,
    /// Its cores, which the slots rows' cores add up to when it has a reading.
    pub cores: Option<f64>,
    pub slots: Vec<SlotUse>,
    /// The slots heading on both surfaces (`slots_head`): `1 of 2 runners busy, 4 pods`.
    pub slots_head: Shown,
    /// Its busy CI slots and local gates, as the slots table has them.
    pub running: Vec<Slot>,
    pub history: Option<HostHistory>,
    /// Its sensors, fans, pods, services, containers and busiest processes now.
    pub live: Option<HostNow>,
    pub recent: Vec<RecentJob>,
    pub alerts: Vec<Alert>,
    /// `<part>: <why>` for each part that could not be read; the rest still show.
    pub errors: Vec<crate::display::Shown>,
}

/// The machine `host` names, as the Machines table has it, through `Infra::aliases`.
pub fn find<'a>(infra: &'a Infra, host: &str) -> Result<&'a Machine, String> {
    let h = infra::host(&infra.aliases(), host);
    infra
        .machines
        .iter()
        .find(|m| m.host == h)
        .ok_or_else(|| format!("{NO_MACHINE} {host}"))
}

/// Its host, then every other name a series gives it: the hostnames `Infra::aliases` maps to it
/// and the hosts its runners report.
pub fn names(infra: &Infra, host: &str) -> Vec<String> {
    let alias = infra.aliases();
    let mut out = vec![host.to_string()];
    let mut more: Vec<&str> = alias
        .iter()
        .filter(|(_, h)| h.as_str() == host)
        .map(|(n, _)| n.as_str())
        .collect();
    more.sort();
    for n in more {
        if !out.iter().any(|o| o == n) {
            out.push(n.to_string());
        }
    }
    out
}

/// Read the page; the one error is a name no machine has. The machine comes from `infra`, its history from Prometheus, its recent jobs from
/// the archive at `jobs`, its alerts from the firing ones in `alerts`, or why they were not read.
pub fn read(
    infra: &Infra,
    host: &str,
    alerts: Result<&[Alert], String>,
    jobs: &JobArchive,
    now: u64,
) -> Result<MachinePage, String> {
    let m = find(infra, host)?;
    let names = names(infra, &m.host);
    let (history, live, boot_pods) = std::thread::scope(|s| {
        let live = s.spawn(|| host_now::read(&names));
        let boot_pods = s.spawn(|| booted_pods(m, &names, now));
        let history = host_history::read(&names, now);
        (
            history,
            live.join().unwrap_or_else(|_| Err("panicked".into())),
            boot_pods.join().unwrap_or_else(|_| Err("panicked".into())),
        )
    });
    Ok(build(
        infra, m, names, history, live, jobs, alerts, boot_pods, now,
    ))
}

/// GitHub's limit on one job's run, so the pods read before a boot cover every job that could span it.
const JOB_LIMIT: u64 = 6 * 3600; // limit(fact): GitHub ends a job at 6 hours

/// The CI job pods placed on a machine `Machine::rebooted` judged recent when it booted: every
/// pod `kube_pod_info` put on its node from `JOB_LIMIT` before the boot to `now`. The runner of an ARC
/// job is its pod, so this is what names the job a boot cut. None read when it did not reboot.
fn booted_pods(m: &Machine, names: &[String], now: u64) -> Result<Vec<String>, String> {
    let Some(boot) = m.boot.filter(|_| m.rebooted.is_some()) else {
        return Ok(vec![]);
    };
    let alt = host_history::alternation(names)?;
    let ns = crate::jobpods::NAMESPACE;
    // From a job's longest run before the boot, so a pod whose last scrape came well before the
    // boot is still named; `cut` keeps only the jobs that were running at the boot.
    let secs = now.saturating_sub(boot as u64) + JOB_LIMIT;
    let q = format!(
        r#"max by (pod) (last_over_time(kube_pod_info{{namespace="{ns}",node=~"{alt}"}}[{secs}s]))"#
    );
    let pods = crate::prom::instant(&crate::prom::base()?, &q)?;
    Ok(pods.iter().map(|s| s.label("pod").to_string()).collect())
}

/// The page from what was read and the archive's jobs on this machine.
#[allow(clippy::too_many_arguments)]
pub fn build(
    infra: &Infra,
    m: &Machine,
    names: Vec<String>,
    history: Result<HostHistory, String>,
    live: Result<HostNow, String>,
    archive: &JobArchive,
    alerts: Result<&[Alert], String>,
    boot_pods: Result<Vec<String>, String>,
    now: u64,
) -> MachinePage {
    let mut errors = vec![];
    let runners = runners(infra, &m.host);
    let history = history
        .map(|mut h| {
            errors.extend(h.errors.drain(..).map(|e| e.full().to_string()));
            errors.extend(h.down_unread.iter().map(|why| format!("down: {why}")));
            h
        })
        .map_err(|e| errors.push(format!("history: {e}")))
        .ok();
    let live = live
        .inspect(|h| errors.extend(h.unread.iter().map(|(part, why)| format!("{part}: {why}"))))
        .map_err(|e| errors.push(format!("now: {e}")))
        .ok();
    let (recent_jobs, rebooted) = jobs(archive, boot_pods, m, &runners, &names, &mut errors);
    let mut page_parts = parts(m, &infra.space.host_or(m), infra.grafana.as_deref(), now);
    page_parts.extend(rebooted);
    let alerts = alerts
        .map(|a| naming(a, &names))
        .map_err(|e| errors.push(format!("alerts: {e}")))
        .unwrap_or_default();
    let (slots, slots_head) = slots(infra, m);
    MachinePage {
        host: m.host.clone(),
        at: now,
        head: Shown::sub(&format!("{}, {}, {}", m.host, m.site, m.state)),
        parts: page_parts,
        cores: m.cores,
        slots,
        slots_head,
        running: infra
            .ci
            .rows
            .iter()
            .filter(|s| s.host == m.host && s.state == "busy")
            .cloned()
            .collect(),
        names,
        machine: m.clone(),
        history,
        live,
        recent: recent_jobs,
        alerts,
        errors: crate::display::Shown::notes(errors),
    }
}

/// The archive's jobs on this machine: its RECENT newest, and the Rebooted part with the jobs its
/// boot cut. A failed read of the archive or of the pods at boot is an error, and the part says so.
fn jobs(
    archive: &JobArchive,
    boot_pods: Result<Vec<String>, String>,
    m: &Machine,
    runners: &HashSet<String>,
    names: &[String],
    errors: &mut Vec<String>,
) -> (Vec<RecentJob>, Option<Part>) {
    let pods = boot_pods
        .map_err(|e| errors.push(format!("pods at boot: {e}")))
        .ok();
    // The pods at the boot are gone from the runner series: one read of the archive (GBs)
    // takes their jobs too, and the recent list leaves them out.
    let gone: HashSet<String> = pods
        .iter()
        .flatten()
        .filter(|p| !runners.contains(*p))
        .cloned()
        .collect();
    let on: HashSet<String> = runners.union(&gone).cloned().collect();
    let all = ran_on(archive, &on, names)
        .map_err(|e| errors.push(format!("ci jobs: {e}")))
        .ok();
    let lost = all
        .as_deref()
        .zip(pods.and(m.boot))
        .map(|(all, boot)| cut(all, boot as i64));
    let recent = all
        .unwrap_or_default()
        .into_iter()
        .filter(|j| !gone.contains(&j.runner))
        .take(RECENT)
        .collect();
    (recent, rebooted(m, lost.as_deref()))
}

/// Its runners' names, from the runner series.
fn runners(infra: &Infra, host: &str) -> HashSet<String> {
    let alias = infra.aliases();
    infra
        .get("runners")
        .iter()
        .filter(|s| infra::host(&alias, s.label("host")) == host)
        .map(|s| s.label("name").to_string())
        .collect()
}

/// A unix time as a date and clock: `Nov 11 18:15`.
fn when(epoch: i64) -> String {
    Local
        .timestamp_opt(epoch, 0)
        .single()
        .map_or("?".into(), |t| t.format("%b %d %H:%M").to_string())
}

/// Its row as labelled parts: Now, CI, Up since, Grafana.
fn parts(m: &Machine, split: &HostSpace, grafana: Option<&str>, at: u64) -> Vec<Part> {
    let mut out = vec![];
    let now = match m.cpu {
        Some(cpu) => {
            let mut bits = vec![format!("cpu {}", crate::jobpods::percent(cpu))];
            if let Some(l) = m.load {
                bits.push(match m.cores {
                    Some(c) => format!("load {l:.1} of {c:.0} cores"),
                    None => format!("load {l:.1}"),
                });
            }
            bits.extend(m.temp.map(|v| format!("{v:.0}C")));
            Part::new("Now", bits.join(", ")).warn(cpu >= 0.9)
        }
        None => Part::new(
            "Now",
            format!(
                "{}: Prometheus has no node exporter series for it",
                crate::reading::NO_DATA
            ),
        )
        .warn(true),
    };
    out.push(now);
    out.extend(space(m, split));
    if m.carries_ci() || m.off > 0 {
        let mut t = match m.booked {
            Some(b) => format!("{} booked, {} running", b.cell(), m.busy),
            None => format!("{} running", m.busy),
        };
        if !m.running.is_empty() {
            t = format!("{t}: {}", Shown::joined(&m.running, ", "));
        }
        if let Some(n) = &m.next {
            t = format!("{t}; next {}", n.line(agent_core::fmt::age));
        }
        if m.off > 0 {
            t = format!("{t}; {} off", m.off);
        }
        out.push(Part::new("CI", t).warn(m.off > 0));
    }
    if let Some(b) = m.boot {
        let up = agent_core::fmt::age(at as i64 - b as i64);
        out.push(Part::new(
            "Up since",
            format!("{}, up {up}", when(b as i64)),
        ));
    }
    if let Some(g) = grafana {
        out.push(
            Part::new("Grafana", "its fleet board")
                .link(Link::Url(format!("{g}/d/{BOARD}?var-host={}", m.host))),
        );
    }
    out
}

/// The Space part: `cores 6.9 of 16 busy (ci 5.8, apps 0.4), mem 39 of 64G, disk 190 of 500G
/// free`, read off the machine's row of the Space table (`workload::HostSpace`), each reading it
/// lacks said as no data; none for a machine with no reading at all.
fn space(m: &Machine, h: &HostSpace) -> Option<Part> {
    if [m.cpu, h.mem_used, h.disk_avail]
        .iter()
        .all(Option::is_none)
    {
        return None;
    }
    let no = crate::reading::NO_DATA;
    // Each class using cores, the free ones left out: what the busy cores are.
    let used: Vec<String> = h
        .classes
        .iter()
        .filter(|u| u.class != workload::FREE)
        .filter_map(|u| {
            Some(format!(
                "{} {}",
                u.class,
                short(u.cores.filter(|c| *c > 0.0)?)
            ))
        })
        .collect();
    let cores = match (h.busy, h.cores) {
        (Some(b), Some(c)) if used.is_empty() => format!("cores {} of {c:.0} busy", short(b)),
        (Some(b), Some(c)) => format!("cores {} of {c:.0} busy ({})", short(b), used.join(", ")),
        _ => format!("cores {no}"),
    };
    let mem = match (h.mem_used, h.mem_total) {
        (Some(u), Some(t)) => format!("mem {} of {}G", whole(u / GIB), whole(t / GIB)),
        _ => format!("mem {no}"),
    };
    let disk = match (h.disk_avail, h.disk_size) {
        (Some(a), Some(s)) => format!("disk {} of {}G free", whole(a / GIB), whole(s / GIB)),
        _ => format!("disk {no}"),
    };
    // Amber on the disk and memory the row marks, so the colour and the numbers are one reading.
    let low = h.hot.iter().any(|k| *k == "mem" || *k == "disk");
    Some(Part::new("Space", format!("{cores}, {mem}, {disk}")).warn(low))
}

/// Each fixed runner on it by name (an ARC runner is its pod, so it is no row of its own), then
/// its job pods by kind with what they request, then the rest of the machine by class
/// (`workload`), the CI class being the rows above; no class rows when it has no split. With
/// them, their heading (`slots_head`).
fn slots(infra: &Infra, m: &Machine) -> (Vec<SlotUse>, Shown) {
    let mut out: Vec<SlotUse> = crate::ci::runners_now(infra)
        .into_iter()
        .filter(|r| r.host == m.host && infra.pod(&r.runner).is_none())
        .map(|r| SlotUse {
            state: r.state,
            job: r.job,
            slot: r.runner,
            ..SlotUse::default()
        })
        .collect();
    out.sort_by(|a, b| {
        natural(&a.slot)
            .cmp(&natural(&b.slot))
            .then_with(|| a.slot.cmp(&b.slot))
    });
    let runners = out.len();
    let busy = out.iter().filter(|s| s.state == "busy").count();
    // (kind, now) -> pods, cores, bytes.
    let mut pods: std::collections::BTreeMap<(&str, &str), (u32, f64, f64)> = Default::default();
    for p in infra.pods.iter().filter(|p| p.node == m.host) {
        let now = match (p.reserved, p.running) {
            (true, _) => "reserved",
            (false, true) => "busy",
            (false, false) => "starting",
        };
        let e = pods.entry((p.kind.as_str(), now)).or_default();
        *e = (e.0 + 1, e.1 + p.cpu, e.2 + p.mem);
    }
    let placed = pods.values().map(|(n, ..)| *n as usize).sum();
    for ((kind, now), (n, cpu, mem)) in pods {
        out.push(SlotUse {
            slot: kind.into(),
            state: now.into(),
            job: agent_core::fmt::counted(n as usize, "pod"),
            cores: Some(cpu),
            mem: Some(mem),
        });
    }
    for u in infra
        .space
        .host(&m.host)
        .into_iter()
        .flat_map(|h| &h.classes)
        .filter(|u| u.class != "ci")
    {
        out.push(SlotUse {
            slot: u.class.into(),
            cores: u.cores,
            mem: u.mem,
            ..SlotUse::default()
        });
    }
    (out, Shown::note(&slots_head(runners, busy, placed)))
}

/// The slots heading: the fixed runners busy of all of them, then the job pods placed there
/// (`1 of 2 runners busy, 4 pods`); empty with neither. A pod kind's row is its pods, never a
/// runner.
fn slots_head(runners: usize, busy: usize, pods: usize) -> String {
    use agent_core::fmt::counted;
    let mut out = vec![];
    if runners > 0 {
        out.push(format!("{busy} of {} busy", counted(runners, "runner")));
    }
    if pods > 0 {
        out.push(counted(pods, "pod"));
    }
    out.join(", ")
}

/// Of a machine's jobs, newest first, the ones its boot at `boot` cut, oldest first: started by the
/// boot, not ended before it, and not passed.
fn cut(jobs: &[RecentJob], boot: i64) -> Vec<RecentJob> {
    let across = |j: &RecentJob| {
        j.started
            .is_some_and(|s| s <= boot && j.took.is_none_or(|t| s + t >= boot))
    };
    jobs.iter()
        .rev()
        .filter(|j| j.result != "success" && across(j))
        .cloned()
        .collect()
}

/// The Rebooted part of a machine `Machine::rebooted` judged recent: when, and the CI jobs the
/// boot cut, oldest first (`cut`); None for jobs that could not be read.
fn rebooted(m: &Machine, cut: Option<&[RecentJob]>) -> Option<Part> {
    let line = m.rebooted.as_ref()?;
    let at = when(m.boot? as i64);
    let jobs = match cut {
        None => "the jobs it cut were not read".to_string(),
        Some([]) => "no CI job in the archive ran across it".to_string(),
        Some(c) => {
            let each: Vec<String> = c
                .iter()
                .map(|j| format!("{} ({} run {} on {})", j.job, j.repo, j.run_id, j.runner))
                .collect();
            format!("it cut {}", each.join(", "))
        }
    };
    let part = Part::new("Rebooted", format!("{line}, at {at}; {jobs}")).warn(true);
    Some(match cut.and_then(|c| c.first()?.url.clone()) {
        Some(u) => part.link(Link::Url(u)),
        None => part,
    })
}

/// The CI jobs that ran on one of `runners`, or on a runner named after one of `names`
/// (`<name>-...`), newest first; the page lists the first `RECENT`.
fn ran_on(
    archive: &JobArchive,
    runners: &HashSet<String>,
    names: &[String],
) -> Result<Vec<RecentJob>, String> {
    let mine = |r: &str| {
        runners.contains(r)
            || names.iter().any(|n| {
                r.strip_prefix(n.as_str())
                    .is_some_and(|x| x.starts_with('-'))
            })
    };
    let probes: Vec<&str> = runners
        .iter()
        .map(String::as_str)
        .chain(names.iter().map(String::as_str))
        .collect();
    let here = |r: run_detail::Record| {
        let (run_id, repo) = (r.run_id, r.repo);
        let jobs: Vec<RecentJob> = (r.jobs.into_iter())
            .filter(|j| j.runner_name.as_deref().is_some_and(mine))
            .map(|j| {
                let started = run_detail::ts(&j.started_at);
                RecentJob {
                    id: j.id,
                    run_id,
                    repo: repo.clone(),
                    job: j.job,
                    runner: j.runner_name.unwrap_or_default(),
                    result: j.result.unwrap_or_default(),
                    started,
                    took: run_detail::span(started, run_detail::ts(&j.completed_at)),
                    url: j.url,
                }
            })
            .collect();
        (!jobs.is_empty()).then_some(jobs)
    };
    let (runs, _) = archive.read(|line| probes.iter().any(|p| line.contains(p)), here)?;
    let mut out: Vec<RecentJob> = runs.into_values().flatten().collect();
    out.sort_by(|a, b| {
        let key = |j: &RecentJob| {
            (
                Reverse(j.started),
                Reverse(j.run_id),
                j.id,
                j.took.is_none(),
            )
        };
        key(a).cmp(&key(b))
    });
    // A job in two records is one row, its finished copy when one has finished.
    let mut seen = HashSet::new();
    out.retain(|j| seen.insert(j.id));
    Ok(out)
}

/// `name` stands alone in `text`: not part of a longer name (`mini` is not in `mac-mini-2`).
fn names_word(text: &str, name: &str) -> bool {
    let part = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    text.match_indices(name).any(|(i, _)| {
        text[..i].chars().next_back().is_none_or(|c| !part(c))
            && text[i + name.len()..]
                .chars()
                .next()
                .is_none_or(|c| !part(c))
    })
}

/// The alerts that name the machine in what, where, about or evidence.
fn naming(alerts: &[Alert], names: &[String]) -> Vec<Alert> {
    alerts
        .iter()
        .filter(|a| {
            [a.what.full(), &a.location, a.about.full(), &a.probe_output]
                .iter()
                .any(|t| names.iter().any(|n| names_word(t, n)))
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job_archive::Held;
    use crate::machines::build as machines;
    use crate::machines::tests::{fleet, series};
    use serde_json::json;

    fn infra() -> Infra {
        let mut i = fleet();
        i.grafana = Some("https://grafana.example".into());
        (i.machines, i.pools) = machines(&i);
        i
    }

    fn page(i: &Infra, host: &str, archive: &str, alerts: &[Alert]) -> MachinePage {
        let m = find(i, host).unwrap();
        let names = names(i, &m.host);
        build(
            i,
            m,
            names,
            Err("prometheus down".into()),
            Err("prometheus down".into()),
            &Held::new(archive),
            Ok(alerts),
            Ok(vec![]),
            1000,
        )
    }

    #[test]
    fn an_unknown_name_is_no_machine() {
        assert_eq!(find(&infra(), "nope").unwrap_err(), "no machine named nope");
    }

    #[test]
    fn a_hostname_finds_the_machine_prometheus_names() {
        let i = infra();
        assert_eq!(find(&i, "cachyos-x8664-main").unwrap().host, "workstation");
        assert_eq!(
            names(&i, "workstation"),
            ["workstation", "cachyos-x8664-main"]
        );
    }

    #[test]
    fn a_host_with_no_exporter_says_why_it_has_no_reading() {
        let i = infra();
        let p = page(&i, "mac-mini", "", &[]);
        assert_eq!(p.parts[0].label, "Now");
        assert_eq!(
            p.parts[0].text,
            "no data: Prometheus has no node exporter series for it"
        );
        assert!(p.parts[0].warn);
        // No reading, so no other or idle: only its runner, which requests nothing.
        let slots: Vec<(&str, &str)> = p
            .slots
            .iter()
            .map(|x| (x.slot.as_str(), x.state.as_str()))
            .collect();
        assert_eq!(slots, [("mini-1", "idle")]);
        assert_eq!(p.slots[0].cores_text(), "");
    }

    #[test]
    fn the_page_reads_its_row_and_links_its_board() {
        let p = page(&infra(), "workstation", "", &[]);
        assert_eq!(p.head, "workstation, local, up");
        let now = &p.parts[0];
        assert!(now.text.full().starts_with("cpu 62%, "), "{}", now.text);
        assert!(now.text.full().contains("71C"));
        assert!(p
            .parts
            .iter()
            .all(|x| x.label != "Governor" && x.label != "Power"));
        let g = p.parts.iter().find(|x| x.label == "Grafana").unwrap();
        assert_eq!(
            g.link,
            Some(Link::Url(
                "https://grafana.example/d/kb-fleet?var-host=workstation".into()
            ))
        );
        assert_eq!(
            p.errors,
            ["history: prometheus down", "now: prometheus down"]
        );
    }

    #[test]
    fn downtime_records_not_read_are_a_page_error_and_stay_on_the_history() {
        let i = infra();
        let m = find(&i, "workstation").unwrap();
        let h = HostHistory {
            down_unread: Some(Shown::note("Loki answer 503")),
            ..HostHistory::default()
        };
        let p = build(
            &i,
            m,
            names(&i, &m.host),
            Ok(h),
            Err("prometheus down".into()),
            &Held::new(""),
            Ok(&[]),
            Ok(vec![]),
            1000,
        );
        assert_eq!(p.errors, ["down: Loki answer 503", "now: prometheus down"]);
        let h = p.history.unwrap();
        assert_eq!(
            h.down_unread.as_ref().map(Shown::full),
            Some("Loki answer 503")
        );
    }

    const G: f64 = GIB;

    /// The fleet with two light job pods and the Unity slot's reservation on the workstation,
    /// one light pod still starting there, one placed on another node, and the workstation's
    /// memory and disk in bytes.
    fn used() -> Infra {
        let mut i = infra();
        let pod = |name: &str, kind: &str, node: &str, running: bool, reserved: bool, cpu: f64| {
            crate::jobpods::JobPod {
                pod: name.into(),
                kind: kind.into(),
                node: node.into(),
                running,
                reserved,
                cpu,
                mem: 4.0 * G,
                ..Default::default()
            }
        };
        i.pods = vec![
            pod("light-a", "arc-org-light", "workstation", true, false, 1.5),
            pod("light-b", "arc-org-light", "workstation", true, false, 1.5),
            pod("slot", "ci-build-slot", "workstation", true, true, 3.0),
            pod("light-c", "arc-org-light", "workstation", false, false, 1.5),
            pod("light-d", "arc-org-light", "tuf-b550", true, false, 1.5),
        ];
        let host = |rule: &str, v: f64| json!({"__name__": rule, "host": "workstation", "v": v.to_string()});
        i.instant.get_mut("cc").unwrap().extend(series(vec![
            host("cc:host_mem_used_bytes", 39.0 * G),
            host("cc:host_mem_total_bytes", 64.0 * G),
            host("cc:host_disk_avail_bytes", 190.0 * G),
            host("cc:host_disk_size_bytes", 500.0 * G),
        ]));
        // The split `workload` reads: 14.88 cores busy, CI's 6 among them.
        let class = |rule: &str, class: &str, v: f64| json!({"__name__": rule, "host": "workstation", "class": class, "v": v.to_string()});
        i.instant.get_mut("cc").unwrap().extend(series(vec![
            class("cc:host_class_cores", "ci", 6.0),
            class("cc:host_class_cores", "apps", 1.0),
            class("cc:host_class_mem_bytes", "apps", 4.0 * G),
            class("cc:host_class_cores", "agents", 0.8),
            class("cc:host_class_cores", "other", 7.08),
            class("cc:host_class_cores", "free", 9.12),
        ]));
        (i.machines, i.pools) = machines(&i);
        i.space = workload::build(&i, &i.machines);
        i
    }

    #[test]
    fn slots_are_each_fixed_runner_then_the_job_pods_by_kind_then_the_other_classes() {
        let i = used();
        let p = page(&i, "workstation", "", &[]);
        let s = &p.slots;
        let rows: Vec<(&str, &str, &str)> = s
            .iter()
            .map(|x| (x.slot.as_str(), x.state.as_str(), x.job.as_str()))
            .collect();
        assert_eq!(
            rows,
            [
                ("ws-unity-1", "busy", "-"),
                ("ws-unity-2", "idle", ""),
                ("arc-org-light", "busy", "2 pods"),
                ("arc-org-light", "starting", "1 pod"),
                ("ci-build-slot", "reserved", "1 pod"),
                ("apps", "", ""),
                ("agents", "", ""),
                ("other", "", ""),
                ("free", "", "")
            ]
        );
        assert_eq!(p.slots_head, "1 of 2 runners busy, 4 pods");
        // A fixed runner requests nothing; a kind's row is what its pods request.
        assert_eq!(
            (s[0].cores_text(), s[0].mem_text()),
            (String::new(), String::new())
        );
        assert_eq!(
            (s[2].cores_text(), s[2].mem_text()),
            ("3.0".into(), "8.0G".into())
        );
        // The classes and the pods placed and running add to the machine's 24.
        let total: f64 = s
            .iter()
            .filter(|x| x.state != "starting")
            .filter_map(|x| x.cores)
            .sum();
        assert!((total - 24.0).abs() < 1e-9);
        assert_eq!(
            (s[5].cores_text(), s[5].mem_text()),
            ("1.0".into(), "4.0G".into())
        );
        assert_eq!(
            (s[8].cores_text(), s[8].mem_text()),
            ("9.1".into(), String::new())
        );
    }

    #[test]
    fn space_says_cores_mem_and_disk_in_gigabytes_and_no_data_for_what_it_lacks() {
        let i = used();
        let p = page(&i, "workstation", "", &[]);
        let sp = p.parts.iter().find(|x| x.label == "Space").unwrap();
        assert_eq!(
            sp.text,
            "cores 14.9 of 24 busy (ci 6.0, apps 1.0, agents 0.8, other 7.1), mem 39 of 64G, disk 190 of 500G free"
        );
        assert!(
            !p.parts[0].text.full().contains("mem"),
            "{}",
            p.parts[0].text
        );
        let p = page(&i, "raspberrypi", "", &[]);
        let sp = p.parts.iter().find(|x| x.label == "Space").unwrap();
        assert_eq!(sp.text, "cores 0.2 of 4 busy, mem no data, disk no data");
        // No reading at all: Now says why, and there is no Space part.
        let p = page(&i, "mac-mini", "", &[]);
        assert!(p.parts.iter().all(|x| x.label != "Space"));
    }

    #[test]
    fn a_half_rounds_up_as_the_web_does_and_slot_ten_sorts_after_slot_two() {
        assert_eq!(whole(12.5), "13");
        let mut names = ["ws-unity-10", "ws-unity-2", "ws-light-1", "ws-unity-1"];
        names.sort_by(|a, b| natural(a).cmp(&natural(b)));
        assert_eq!(
            names,
            ["ws-light-1", "ws-unity-1", "ws-unity-2", "ws-unity-10"]
        );
    }

    #[test]
    fn space_is_amber_on_the_disk_it_prints_not_another_disk() {
        let m = |avail: f64, fullest: f64| Machine {
            host: "h".into(),
            cpu: Some(0.1),
            cores: Some(4.0),
            disk_avail: Some(avail * GIB),
            disk_size: Some(100.0 * GIB),
            disk: Some(fullest),
            ..Machine::default()
        };
        // 38% free on the printed disk while another disk is at 5%: plain.
        let row = |m: &Machine| workload::Space::default().host_or(m);
        assert!(!space(&m(38.0, 0.05), &row(&m(38.0, 0.05))).unwrap().warn);
        // 10% free on the printed disk: amber, whatever the fullest one says.
        assert!(space(&m(10.0, 0.5), &row(&m(10.0, 0.5))).unwrap().warn);
    }

    #[test]
    fn recent_jobs_are_the_hosts_runners_newest_first() {
        let i = infra();
        let line = |run: u64, runner: &str, start: &str| {
            format!(
                r#"{{"forge":"github","repo":"o/r","run_id":{run},"attempt":1,"jobs":[{{"id":{run}0,"name":"Tests","conclusion":"success","runner_name":"{runner}","started_at":"{start}","completed_at":"2026-11-11T10:10:00Z","url":"https://gh/j/{run}"}}]}}"#
            )
        };
        let text = [
            line(1, "ws-unity-1", "2026-11-11T10:00:00Z"),
            line(2, "mini-1", "2026-11-11T10:01:00Z"),
            line(3, "ws-unity-2", "2026-11-11T10:05:00Z"),
            line(4, "cachyos-x8664-main-gate", "2026-11-11T10:02:00Z"),
        ]
        .join("\n");
        let p = page(&i, "workstation", &text, &[]);
        let ids: Vec<u64> = p.recent.iter().map(|j| j.run_id).collect();
        assert_eq!(ids, [3, 4, 1]);
        assert_eq!(p.recent[2].took, Some(600));
        assert_eq!(
            p.recent[0].link("job"),
            Some(Link::Url("https://gh/j/3".into()))
        );
        assert_eq!(p.recent[0].link("repo"), Some(Link::to(Kind::CiRun, "3")));
    }

    /// The workstation booted 2026-12-02T17:00:00Z and read at 17:05, with an archive of four jobs
    /// around that boot.
    fn reboot_case() -> (Infra, String) {
        let mut i = infra();
        crate::machines::tests::booted(&mut i, 1_796_231_100, &[("workstation", 300)]);
        (i.machines, i.pools) = machines(&i);
        let job = |run: u64, runner: &str, start: &str, end: &str, end_as: &str| {
            format!(
                r#"{{"forge":"github","repo":"o/r","run_id":{run},"attempt":1,"jobs":[{{"id":{run}0,"name":"rust","conclusion":{end_as},"runner_name":"{runner}","started_at":"{start}","completed_at":{end},"url":"https://gh/j/{run}"}}]}}"#
            )
        };
        let (lost, failed) = (r#""2026-12-02T17:14:00Z""#, r#""failure""#);
        let text = [
            // An ARC pod on the node at the boot, marked lost 14 minutes later: cut.
            job(1, "arc-runner-a", "2026-12-02T16:50:00Z", lost, failed),
            // Ended before the boot: not cut.
            job(
                2,
                "ws-unity-1",
                "2026-12-02T16:40:00Z",
                r#""2026-12-02T16:55:00Z""#,
                failed,
            ),
            // Not marked yet: cut.
            job(3, "ws-unity-2", "2026-12-02T16:58:00Z", "null", "null"),
            // A pod on another node: not this machine's.
            job(4, "arc-runner-b", "2026-12-02T16:50:00Z", lost, failed),
        ]
        .join("\n");
        (i, text)
    }

    fn reboot_page(i: &Infra, text: &str, pods: Result<Vec<String>, String>) -> MachinePage {
        let m = find(i, "workstation").unwrap();
        let down = "prometheus down".to_string();
        let (history, live) = (Err(down.clone()), Err(down));
        build(
            i,
            m,
            names(i, &m.host),
            history,
            live,
            &Held::new(text),
            Ok(&[]),
            pods,
            1_796_231_100,
        )
    }

    fn rebooted_part(p: &MachinePage) -> Option<&Part> {
        p.parts.iter().find(|x| x.label == "Rebooted")
    }

    #[test]
    fn a_reboot_5_minutes_ago_names_the_jobs_it_cut() {
        let (i, text) = reboot_case();
        let p = reboot_page(&i, &text, Ok(vec!["arc-runner-a".into()]));
        let part = rebooted_part(&p).unwrap();
        assert!(part.warn);
        assert!(
            part.text.full().starts_with("rebooted 5m ago, at "),
            "{}",
            part.text
        );
        let cut = "; it cut rust (o/r run 1 on arc-runner-a), rust (o/r run 3 on ws-unity-2)";
        assert!(part.text.full().ends_with(cut), "{}", part.text);
        assert_eq!(part.link, Some(Link::Url("https://gh/j/1".into())));
    }

    #[test]
    fn a_reboot_whose_pods_were_not_read_says_so_and_no_boot_has_no_part() {
        let (i, text) = reboot_case();
        // Pods unread: the page says so, never that nothing was cut.
        let p = reboot_page(&i, &text, Err("503".into()));
        let part = rebooted_part(&p).unwrap();
        assert!(
            part.text
                .full()
                .ends_with("; the jobs it cut were not read"),
            "{}",
            part.text
        );
        assert!(p.errors.iter().any(|e| e.full() == "pods at boot: 503"));
        // A machine that did not reboot has no such part.
        assert!(rebooted_part(&page(&infra(), "workstation", &text, &[])).is_none());
    }

    #[test]
    fn alerts_are_the_ones_naming_it_as_a_whole_word() {
        let a = |what: &str| Alert {
            what: crate::display::Shown::note(what),
            ..Default::default()
        };
        let alerts = [
            a("workstation is hot"),
            a("workstation-2 is hot"),
            a("disk full on cachyos-x8664-main."),
            a("all quiet"),
        ];
        let p = page(&infra(), "workstation", "", &alerts);
        let what: Vec<&str> = p.alerts.iter().map(|x| x.what.text()).collect();
        assert_eq!(
            what,
            ["workstation is hot", "disk full on cachyos-x8664-main."]
        );
    }
}
