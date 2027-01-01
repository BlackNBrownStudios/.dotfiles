//! Every machine and every job kind, as the two tables both surfaces draw (Infra > Machines):
//! one row per machine with its readings, busy of its CI slots (each slot once), what they are
//! doing and what runs there; one row per job kind with its queue, the machines running its
//! jobs, and its last day. A slot can
//! take several kinds, so the kinds' slot counts overlap and never add up to the head. Built
//! once in `infra::prometheus` from the series it already read, so the hub TUI and agent-web
//! never join runners to machines themselves.
//!
//! A machine is one name. A runner can name it by its hostname where Prometheus
//! names it otherwise (`cachyos-x8664-main` is `workstation`); `Infra::aliases` joins the two.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::Serialize;

use crate::display::Shown;
use crate::infra::{self, Infra};
use crate::links::{Kind, Link};
use crate::prom::Series;
use crate::reading::NO_DATA;
use crate::table::{Row, Sum, Val};
use crate::vocab::{pass_level, Level};

/// The job kind a machine's local Unity gates count under.
pub const LOCAL_POOL: &str = "gates";

/// Where a reading turns amber (red for the disk's last tenth): the one judgement both surfaces
/// draw, so a cell is the same hue in `hub` and in agent-web. A disk under `DISK_LOW` free is the
/// NodeDiskLow alert's line and under `DISK_CRIT` NodeDiskCritical's (home-config).
pub const CPU_HOT: f64 = 0.9;
pub const MEM_HIGH: f64 = 0.9;
pub const DISK_LOW: f64 = 0.2;
pub const DISK_CRIT: f64 = 0.1;
/// Load past this many times its cores.
pub const LOAD_PER_CORE: f64 = 1.5;
/// A CI machine that booted this recently says so on its row and page (`Machine::rebooted`): a
/// job running there then lost its runner, and GitHub marks it failed minutes later. A day, the
/// CI line's failed window.
pub const REBOOTED_WITHIN: i64 = 24 * 3600; // mechanism: the CI line's failed window, so a boot shows while its reds do

/// The hue of each judged cell of a machine row (`Machine::levels`). `Ok` is plain, `Neutral` a
/// reading nobody takes (muted), `Warn` amber and `Bad` red.
#[derive(Serialize, Default, Clone, Copy, Debug, PartialEq)]
pub struct Levels {
    pub cpu: Level,
    pub mem: Level,
    pub load: Level,
    pub temp: Level,
    pub disk: Level,
    pub booked: Level,
}

/// One machine: anything Prometheus has readings for, or a CI runner or gate names.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct Machine {
    pub host: String,
    /// `cloud` when any of its runners is, else `local`.
    #[serde(rename = "where")]
    pub site: String,
    /// `up` with readings, `NO_DATA` without; a cluster node that is not Ready, quarantined
    /// or cordoned says so instead (`jobpods::node_states`).
    pub state: String,
    /// Jobs running: its busy fixed slots (`ci::slots_by_host`) plus the job pods placed on it
    /// (`jobpods`). `slots`: its fixed slots, each once, running or idle (the mac-mini's macOS
    /// runners). `off`: its runners on the Down list
    /// (`Infra::runners_down`, filled by `Infra::derive`).
    pub busy: u32,
    pub slots: u32,
    /// Its fixed slots running a job, `busy` less the job pods (`slot_units`).
    pub slot_busy: u32,
    pub off: u32,
    pub cpu: Option<f64>,
    pub cpu6h: Option<f64>,
    pub load: Option<f64>,
    pub cores: Option<f64>,
    pub mem: Option<f64>,
    /// Memory used and its total, bytes (`cc:host_mem_{used,total}_bytes`).
    pub mem_used: Option<f64>,
    pub mem_total: Option<f64>,
    pub temp: Option<f64>,
    /// Free share of its fullest disk.
    pub disk: Option<f64>,
    /// That disk's free bytes and size (`cc:host_disk_{avail,size}_bytes`).
    pub disk_avail: Option<f64>,
    pub disk_size: Option<f64>,
    /// Each core's busy share, in core order.
    pub core_busy: Vec<f64>,
    /// The CPU and memory every pod placed on it requests (job pods, the build-slot hold, other
    /// namespaces' pods) against its allocatable (`jobpods::booked`);
    /// None for a machine that is no CI node.
    pub booked: Option<crate::jobpods::Booked>,
    /// Each job running there by kind and repo (`ci::running_by_host`): `[unity] unity-core-playground x2`.
    pub running: Vec<Shown>,
    /// The oldest waiting job that fits it (`ci::next_by_host`).
    pub next: Option<crate::ci::Next>,
    /// What its cores and memory go to, one line per class (`workload::Use::line`); empty with
    /// no class reading.
    pub split: Vec<Shown>,
    /// When it last booted, unix seconds.
    pub boot: Option<f64>,
    /// `rebooted 41m ago` for a CI machine that booted under `REBOOTED_WITHIN` before the read
    /// (`Infra::at`), judged once here so the CI MACHINES row and agent-web say the same; none
    /// otherwise. Its page names the jobs the boot cut (`machine_page`).
    pub rebooted: Option<Shown>,
    /// The hue of each cell, judged once (`levels`, set by `build`).
    pub level: Levels,
}

impl Machine {
    /// The hue of each cell. Disk is red under `DISK_CRIT` free, amber under `DISK_LOW`; a cloud
    /// machine with no disk reading is amber, since the AWS hosts are never scraped and nothing
    /// alerts on their disks, and any other with none is muted.
    pub fn levels(&self) -> Levels {
        let over = |v: Option<f64>, line: f64| match v.is_some_and(|v| v > line) {
            true => Level::Warn,
            false => Level::Ok,
        };
        Levels {
            cpu: over(self.cpu, CPU_HOT),
            mem: match self.mem.is_some_and(|m| m >= MEM_HIGH) {
                true => Level::Warn,
                false => Level::Ok,
            },
            load: match (self.load, self.cores) {
                (Some(l), Some(c)) if l > c * LOAD_PER_CORE => Level::Warn,
                _ => Level::Ok,
            },
            temp: match self.temp.is_some_and(|t| t >= crate::host_now::HOT_C) {
                true => Level::Warn,
                false => Level::Ok,
            },
            disk: match self.disk {
                None if self.site == "cloud" => Level::Warn,
                None => Level::Neutral,
                Some(f) if f < DISK_CRIT => Level::Bad,
                Some(f) if f < DISK_LOW => Level::Warn,
                Some(_) => Level::Ok,
            },
            booked: match self.off > 0 || self.booked.is_some_and(|b| b.share() >= 1.0) {
                true => Level::Warn,
                false => Level::Ok,
            },
        }
    }

    /// It is a CI node, has a fixed slot, or runs a job.
    pub fn carries_ci(&self) -> bool {
        self.booked.is_some() || self.slots > 0 || !self.running.is_empty()
    }

    /// UNITS and TAKEN of a machine outside the pod pool with fixed slots (the mac-mini's
    /// macOS runners): 1 slot is 1 unit, so 1 job takes 1 (`1`, `1 100%`). They are no
    /// part of the pool, whose unit is a CI core (`jobpods::Units`). None for a CI node, whose
    /// cells are its `booked`, and for a machine with no slot.
    pub fn slot_units(&self) -> Option<SlotUnits> {
        if self.slots == 0 || self.booked.is_some_and(|b| b.on_ci()) {
            return None;
        }
        let taken = self.slot_busy.min(self.slots);
        let share = f64::from(taken) / f64::from(self.slots);
        Some(SlotUnits {
            units: self.slots,
            taken,
            share,
        })
    }

    /// The share of its CI units taken: a CI node's fuller of CPU and memory (`Booked::share`), a
    /// slot machine's busy slots (`slot_units`), 0 for neither. The CI MACHINES table sorts on it
    /// and marks TAKEN amber at 1.
    pub(crate) fn ci_share(&self) -> f64 {
        match self.booked.filter(|b| b.on_ci()) {
            Some(b) => b.share(),
            None => self.slot_units().map_or(0.0, |s| s.share),
        }
    }

    /// Memory used of its total and free disk, short: `33/123G 482G free`, `1.5T free`. A
    /// missing reading is no data, never 0.
    pub fn space(&self) -> String {
        let b = crate::host_now::bytes;
        let mem = match (self.mem_used, self.mem_total) {
            (Some(u), Some(t)) => {
                let (u, t) = (b(u), b(t));
                // `33/123G`: one unit when both share it.
                match u.strip_suffix(&t[t.len() - 1..]) {
                    Some(n) => format!("{n}/{t}"),
                    None => format!("{u}/{t}"),
                }
            }
            (Some(u), None) => b(u),
            _ => String::new(),
        };
        let disk = self.disk_avail.map(|f| format!("{} free", b(f)));
        match (mem.is_empty(), disk) {
            (true, None) => NO_DATA.into(),
            (true, Some(d)) => d,
            (false, None) => mem,
            (false, Some(d)) => format!("{mem} {d}"),
        }
    }

    /// `5.1/32 4.0G/92G`, what its job pods book of its CPU and memory, or `-` on no CI node.
    pub fn booked_cell(&self) -> String {
        self.booked.map_or("-".into(), |b| b.cell())
    }
}

/// One kind of job, or the local Unity gates: its jobs running now, the slots that could start
/// one now, and the last day of its queue.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct Pool {
    pub pool: String,
    /// Its jobs running now: its job pods and busy fixed slots (`running_by_kind`). None with no
    /// pod or runner read.
    pub running: Option<f64>,
    /// The runners that could take its jobs (`cc:pool_slots`): a scale set counts its most pods,
    /// so 0 is a pool switched off (Unity at `maxRunners` 0). None with no series.
    pub slots: Option<f64>,
    pub waiting: Option<f64>,
    /// Seconds the oldest waiting job has waited.
    pub oldest: Option<f64>,
    /// Jobs it finished in the last hour and five hours (`cc:pool_done_1h`, `_5h`, by finish
    /// time): None before the exporter reports the window, 0 for a quiet one. Beside `done`.
    pub done_1h: Option<f64>,
    pub done_5h: Option<f64>,
    /// Passed of passed and failed over the same windows (`cc:pool_pass_ratio_1h`, `_5h`), as `pass`.
    pub pass_1h: Option<f64>,
    pub pass_5h: Option<f64>,
    pub done: Option<f64>,
    /// Seconds a finished job of the kind usually runs: the exporter's 24h median over every
    /// workflow (`cc:pool_run_seconds_24h`). None for the local gates and before it reports.
    pub usual: Option<f64>,
    pub pass: Option<f64>,
    /// Its pass rate's hue (`vocab::pass_level`), set by `pools`.
    pub pass_level: Level,
    /// The machines running its jobs now, the most first.
    pub machines: Vec<Seat>,
}

/// A machine running jobs of a kind, and how many: its job pods of the kind and its busy fixed
/// slots running one; for the local gates, the gates running there.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Seat {
    pub host: String,
    pub running: u32,
    /// Its machine page; the web gets it as its href.
    #[serde(rename = "href")]
    pub link: Link,
}

impl Pool {
    /// `deskslim-2 5, ms-a2 4`: where its jobs run now, each machine's count.
    fn machines_cell(&self) -> Val {
        let m: Vec<String> = self
            .machines
            .iter()
            .map(|s| format!("{} {}", s.host, s.running))
            .collect();
        Val::word(&m.join(", "))
    }

    /// No runner of it can exist (`slots` 0) and none of its jobs run (read, not unread): its pool is switched off, so
    /// a job asking for it waits for ever, not for a runner to free.
    pub fn off(&self) -> bool {
        self.slots == Some(0.0) && self.running == Some(0.0)
    }

    /// The kind's state word, its phone card's pill: off when switched off, waiting while a job
    /// waits, running while one runs, no data with neither read, else idle.
    pub fn state(&self) -> &'static str {
        if self.off() {
            OFF
        } else if self.waiting.is_some_and(|w| w > 0.0) {
            "waiting"
        } else if self.running.is_some_and(|r| r > 0.0) {
            "running"
        } else if self.running.is_none() && self.waiting.is_none() {
            NO_DATA
        } else {
            "idle"
        }
    }

    /// `off`, or `off, its 19 waiting jobs never start`: what the row says of a pool switched off.
    pub fn off_line(&self) -> Option<String> {
        self.off().then(|| match self.waiting.filter(|w| *w > 0.0) {
            Some(w) if w <= 1.0 => "off, its waiting job never starts".into(),
            Some(w) => format!("off, its {w:.0} waiting jobs never start"),
            None => OFF.into(),
        })
    }

    pub fn hosts(&self) -> impl Iterator<Item = &str> {
        self.machines.iter().map(|s| s.host.as_str())
    }
}

/// The CI MACHINES cells of a machine outside the pod pool (`Machine::slot_units`).
#[derive(Clone, Debug, PartialEq)]
pub struct SlotUnits {
    /// Its fixed slots.
    pub units: u32,
    /// Its slots running a job.
    pub taken: u32,
    /// Busy slots of its slots.
    pub share: f64,
}

impl SlotUnits {
    /// The TAKEN cell, `1 50%`.
    pub fn taken_cell(&self) -> String {
        format!("{} {}", self.taken, crate::jobpods::percent(self.share))
    }
}

/// The machines table on both surfaces.
impl Row for Machine {
    const COLUMNS: &'static [&'static str] = &[
        "machine", "state", "booked", "cpu", "6h", "load", "mem", "temp", "disk", "running",
        "next", "up",
    ];
    const STATES: &'static [&'static str] = &["all", "busy", "idle", NO_DATA, "cloud"];
    const FACETS: &'static [&'static str] = &["state"];
    const KEY: &'static [&'static str] = &["machine"];
    const HIDE_EMPTY: bool = true;
    const LEAD: &'static str = "machine";
    const GLANCE: &'static [&'static str] = &["state", "booked", "cpu"];
    const STATUS: &'static str = "state";

    fn val(&self, col: &str) -> Val {
        match col {
            "machine" => Val::word(&self.host),
            "state" => Val::word(&self.state),
            "booked" => self.booked.map(|b| b.share()).into(),
            "cpu" => self.cpu.into(),
            "6h" => self.cpu6h.into(),
            "load" => self.load.into(),
            "mem" => self.mem.into(),
            "temp" => self.temp.into(),
            "disk" => self.disk.into(),
            "running" => Val::word(&Shown::joined(&self.running, ", ")),
            "next" => self
                .next
                .as_ref()
                .map_or(Val::None, |n| Val::Text(n.line(agent_core::fmt::age))),
            "up" => self.boot.into(),
            _ => Val::None,
        }
    }
    fn in_state(&self, s: &str) -> bool {
        match s {
            "busy" => self.busy > 0,
            "idle" => (self.slots > 0 || self.booked.is_some()) && self.busy == 0,
            NO_DATA => self.state == NO_DATA,
            "cloud" => self.site == "cloud",
            // A node state (`NotReady`, `quarantined`, `cordoned`), alone or joined.
            _ => self.state.split(", ").any(|p| p == s),
        }
    }
    /// A bare word finds a machine by its name, what its slots do and its jobs.
    fn text(&self) -> String {
        let mut t = vec![self.host.clone(), self.site.clone(), self.state.clone()];
        t.extend(self.running.iter().map(|r| r.full().to_string()));
        if let Some(n) = &self.next {
            t.push(n.job.clone());
            t.push(n.repo.clone());
        }
        t.join("\n").to_lowercase()
    }
    fn link(&self, col: &str) -> Option<Link> {
        match col {
            "machine" => Some(Link::to(Kind::Machine, &self.host)),
            _ => None,
        }
    }
}

/// The job kinds table on both surfaces (section `pools`), the longest queue first: its jobs
/// running, queue and last day, and the machines that take it.
impl Row for Pool {
    const COLUMNS: &'static [&'static str] = &[
        "pool", "state", "running", "waiting", "oldest", "done_1h", "done_5h", "done", "usual",
        "pass", "machines",
    ];
    const STATES: &'static [&'static str] = &["all", "waiting"];
    const FACETS: &'static [&'static str] = &[];
    const KEY: &'static [&'static str] = &["pool"];
    const SUMS: &'static [(&'static str, Sum)] = &[
        ("running", Sum::Count),
        ("waiting", Sum::Count),
        ("done_1h", Sum::Count),
        ("done_5h", Sum::Count),
        ("done", Sum::Count),
    ];
    const HIDE_EMPTY: bool = true;
    const LEAD: &'static str = "pool";
    const GLANCE: &'static [&'static str] = &["state", "waiting", "pass"];
    const STATUS: &'static str = "state";
    const LEGEND: &'static [(&'static str, &'static str)] = &[(
        "usual",
        "how long a finished job of the kind usually runs, the median over the last 24h",
    )];

    fn val(&self, col: &str) -> Val {
        match col {
            "pool" => Val::word(&self.pool),
            "state" => Val::word(self.state()),
            "running" if self.off() => Val::word(OFF),
            "running" => self.running.into(),
            "waiting" => self.waiting.into(),
            "oldest" => self.oldest.into(),
            "done_1h" => self.done_1h.into(),
            "done_5h" => self.done_5h.into(),
            "done" => self.done.into(),
            "usual" => self.usual.into(),
            "pass" => self.pass.into(),
            "machines" => match self.off_line() {
                Some(l) => Val::word(&l),
                None => self.machines_cell(),
            },
            _ => Val::None,
        }
    }
    fn in_state(&self, s: &str) -> bool {
        match s {
            "waiting" => self.waiting.is_some_and(|x| x > 0.0),
            _ => false,
        }
    }
    fn link(&self, col: &str) -> Option<Link> {
        match col {
            "pool" => Some(Link::to(Kind::Pool, &self.pool)),
            _ => None,
        }
    }
}

/// The machine of that name, added when new.
fn at(by: &mut BTreeMap<String, Machine>, h: String) -> &mut Machine {
    by.entry(h.clone()).or_insert_with(|| Machine {
        host: h,
        site: "local".into(),
        ..Default::default()
    })
}

/// A per-core label (`3`, or `0,1` for a core and its thread) as numbers to sort by.
fn core_key(cpu: &str) -> Vec<u32> {
    cpu.split(',')
        .map(|c| c.trim().parse().unwrap_or(u32::MAX))
        .collect()
}

/// Every machine and every pool. Machines that carry CI first, then the busiest; pools the
/// longest queue first.
pub fn build(infra: &Infra) -> (Vec<Machine>, Vec<Pool>) {
    let alias = infra.aliases();
    let cc = infra.cc_values();
    let pools = pools(infra, &cc, &alias);
    let by = seated(infra, &cc, &alias);
    let mut out = read_machines(infra, &cc, &alias, by);
    out.sort_by(|a, b| {
        b.carries_ci()
            .cmp(&a.carries_ci())
            .then_with(|| b.cpu.unwrap_or(-1.0).total_cmp(&a.cpu.unwrap_or(-1.0)))
            .then_with(|| a.host.cmp(&b.host))
    });
    (out, pools)
}

/// Every machine a series or runner names, with its CI seats: runners, off, slots, booked pods,
/// busy and running jobs, and the next job.
fn seated(
    infra: &Infra,
    cc: &HashMap<String, f64>,
    alias: &HashMap<String, String>,
) -> BTreeMap<String, Machine> {
    let mut by: BTreeMap<String, Machine> = BTreeMap::new();
    for h in cc
        .keys()
        .filter_map(|k| k.strip_prefix("cc:host_cores/").map(String::from))
    {
        at(&mut by, h);
    }
    let gone = crate::ci::gone_runners(infra);
    for s in infra.get("runners") {
        if gone.contains(s.label("name")) {
            continue;
        }
        let mm = at(&mut by, infra.runner_host(alias, s));
        if s.label("site") == "cloud" {
            mm.site = "cloud".into();
        }
    }
    // Off is the Down list's count here, so a stale runner the Down list leaves out never reads
    // `+N off` on its machine.
    for s in &infra.down {
        at(&mut by, infra::host(alias, s.label("host"))).off += 1;
    }
    for (h, (b, n)) in crate::ci::slots_by_host(infra) {
        let mm = at(&mut by, h);
        (mm.busy, mm.slot_busy, mm.slots) = (b, b, n);
    }
    for (h, b) in crate::jobpods::booked(infra, &infra.pods) {
        at(&mut by, h).booked = Some(b);
    }
    // A pod counts as a job only once its runner reports one: a pod placed and starting books its
    // node and is a `starting` row, a Forgejo pod polling for work is idle (`ci::Glance::idle`).
    let busy = crate::ci::busy_runners(infra);
    for p in infra
        .pods
        .iter()
        .filter(|p| p.running && !p.reserved && !p.node.is_empty())
        .filter(|p| busy.contains(p.pod.as_str()))
    {
        at(&mut by, p.node.clone()).busy += 1;
    }
    for (h, jobs) in crate::ci::running_by_host(infra) {
        at(&mut by, h).running = jobs.iter().map(|j| Shown::sub(j)).collect();
    }
    for (h, n) in crate::ci::next_by_host(infra) {
        at(&mut by, h).next = Some(n);
    }
    by
}

/// Each machine with its readings, state, levels and reboot note, then GitHub's own runners as
/// one more.
fn read_machines(
    infra: &Infra,
    cc: &HashMap<String, f64>,
    alias: &HashMap<String, String>,
    by: BTreeMap<String, Machine>,
) -> Vec<Machine> {
    let host = |s: &Series| infra::host(alias, s.label("host"));
    let get = |rule: &str, h: &str| cc.get(&format!("{rule}/{h}")).copied();
    let mut cores: HashMap<String, Vec<(Vec<u32>, f64)>> = HashMap::new();
    for s in infra.get("cores") {
        cores
            .entry(host(s))
            .or_default()
            .push((core_key(s.label("cpu")), s.value.unwrap_or(0.0)));
    }
    let one = |q: &str| -> HashMap<String, f64> {
        infra
            .get(q)
            .iter()
            .filter_map(|s| Some((host(s), s.value?)))
            .collect()
    };
    let (disk, boot) = (one("disk"), one("boot"));
    let node_state = crate::jobpods::node_states(infra);
    by.into_values()
        .map(|mut mm| {
            let h = mm.host.clone();
            mm.cpu = get("cc:host_cpu_busy_ratio", &h);
            mm.cpu6h = get("cc:host_cpu_busy_ratio:avg6h", &h);
            mm.load = get("cc:host_load1", &h);
            mm.cores = get("cc:host_cores", &h);
            mm.mem = get("cc:host_mem_used_ratio", &h);
            mm.mem_used = get("cc:host_mem_used_bytes", &h);
            mm.mem_total = get("cc:host_mem_total_bytes", &h);
            mm.disk_avail = get("cc:host_disk_avail_bytes", &h);
            mm.disk_size = get("cc:host_disk_size_bytes", &h);
            mm.temp = get("cc:host_temp_c", &h);
            mm.disk = disk.get(&h).copied();
            mm.boot = boot.get(&h).copied();
            if let Some(mut c) = cores.remove(&h) {
                c.sort_by(|a, b| a.0.cmp(&b.0));
                mm.core_busy = c.into_iter().map(|(_, v)| v).collect();
            }
            mm.state = state_of(&mm, node_state.get(&h));
            (mm.level, mm.rebooted) = (mm.levels(), rebooted(&mm, infra.at as i64));
            mm
        })
        .chain(hosted_machine(infra))
        .collect()
}

/// `rebooted 41m ago` when a CI machine booted at most `REBOOTED_WITHIN` before `now`. A boot
/// after `now` (a clock skew) counts as just now.
fn rebooted(m: &Machine, now: i64) -> Option<Shown> {
    let ago = now - m.boot? as i64;
    (m.carries_ci() && ago <= REBOOTED_WITHIN)
        .then(|| Shown::note(&format!("rebooted {} ago", agent_core::fmt::age(ago))))
}

/// Its cluster node's state when it is one, else `up` with any reading and `NO_DATA` with none.
fn state_of(m: &Machine, node: Option<&String>) -> String {
    match node {
        Some(n) => n.clone(),
        None if [m.cpu, m.load, m.cores, m.mem].iter().any(Option::is_some) => "up".into(),
        None => NO_DATA.into(),
    }
}

/// GitHub's own runners as one machine, `ci::HOSTED`: its jobs by kind and repo
/// (`github_hosted_jobs_running{pool}`) and no readings, since GitHub's hosts are not ours to
/// scrape, so its state says whose they are and its disk is muted rather than amber. None while
/// none run or the `hosted` query is unread, so the row never reads 0 on a guess.
fn hosted_machine(infra: &Infra) -> Option<Machine> {
    let busy = crate::ci::hosted_running(infra).filter(|n| *n > 0)?;
    let mut jobs: BTreeMap<String, u32> = BTreeMap::new();
    for s in infra.get("hosted") {
        let kind = match s.label("pool") {
            "" => "other",
            k => k,
        };
        *jobs
            .entry(format!("[{kind}] {}", s.label("repo")))
            .or_default() += s.value.unwrap_or(0.0).max(0.0).round() as u32;
    }
    jobs.retain(|_, n| *n > 0);
    let mut m = Machine {
        host: crate::ci::HOSTED.into(),
        site: "cloud".into(),
        state: "github".into(),
        busy,
        running: crate::ci::job_lines(jobs)
            .iter()
            .map(|j| Shown::sub(j))
            .collect(),
        ..Default::default()
    };
    m.level = Levels {
        disk: Level::Neutral,
        ..m.levels()
    };
    Some(m)
}

/// The jobs running now by kind and machine: each running job pod by the kind its runner reports
/// (`Infra::job_kinds`; one with no job yet is no kind's), each busy fixed slot by the kind
/// of job it runs (`Slot::pool`), and GitHub's own runners' jobs by the kind the exporter gives
/// them (`github_hosted_jobs_running{pool}`) on machine `ci::HOSTED`. Needs the CI board built
/// (`Infra::derive` builds it first).
pub fn running_by_kind(infra: &Infra) -> BTreeMap<String, BTreeMap<String, u32>> {
    let kinds = infra.job_kinds();
    let mut by: BTreeMap<String, BTreeMap<String, u32>> = BTreeMap::new();
    let mut add = |kind: &str, host: &str, n: u32| {
        *by.entry(kind.into())
            .or_default()
            .entry(host.into())
            .or_default() += n;
    };
    // A job whose labels name no kind is `other`'s: it runs, so the table counts it as the head does.
    let busy = crate::ci::busy_runners(infra);
    for p in infra
        .pods
        .iter()
        .filter(|p| p.running && !p.reserved && !p.node.is_empty())
        .filter(|p| busy.contains(p.pod.as_str()))
    {
        add(
            kinds.get(p.pod.as_str()).map_or(OTHER_POOL, |k| k),
            &p.node,
            1,
        );
    }
    for r in infra.ci.rows.iter().filter(|r| r.state == "busy" && !r.pod) {
        add(
            if r.pool.is_empty() {
                OTHER_POOL
            } else {
                &r.pool
            },
            &r.host,
            1,
        );
    }
    for s in infra.get("hosted") {
        let n = s.value.unwrap_or(0.0).max(0.0).round() as u32;
        if n > 0 {
            let kind = s.label("pool");
            add(
                if kind.is_empty() { OTHER_POOL } else { kind },
                crate::ci::HOSTED,
                n,
            );
        }
    }
    by
}

/// What a pool's row says of a kind whose pool is switched off (`Pool::off`).
const OFF: &str = "off";

/// The exporter's bucket for a job no kind's label names (`cc:pool_*{pool="other"}`).
const OTHER_POOL: &str = "other";

/// The pools the slots, waiting and done series name.
fn pool_names(cc: &HashMap<String, f64>) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for rule in ["cc:pool_slots", "cc:pool_waiting", "cc:pool_done_24h"] {
        let pre = format!("{rule}/");
        names.extend(
            cc.keys()
                .filter_map(|k| k.strip_prefix(&pre).map(String::from)),
        );
    }
    names
}

/// Every pool a `cc:pool_*` series names, then the local gates as one pool over the machines
/// that run them; the longest queue first.
fn pools(infra: &Infra, cc: &HashMap<String, f64>, alias: &HashMap<String, String>) -> Vec<Pool> {
    // A kind with a job running is a row, named by the series or not (`other`).
    let running = running_by_kind(infra);
    let read = kinds_read(infra);
    let get = |rule: &str, k: &str| cc.get(&format!("{rule}/{k}")).copied();
    let mut out: Vec<Pool> = kind_names(infra, cc, &running)
        .into_iter()
        .map(|p| Pool {
            running: match (p.as_str(), crate::ci::forgejo_running(infra)) {
                // Forgejo's own count of jobs running, which no pod or runner row says.
                (crate::ci::FORGEJO_POOL, Some(n)) => Some(n as f64),
                _ => read.then(|| {
                    running
                        .get(p.as_str())
                        .map_or(0, |by| by.values().sum::<u32>()) as f64
                }),
            },
            slots: get("cc:pool_slots", &p),
            waiting: get("cc:pool_waiting", &p),
            oldest: get("cc:pool_oldest_wait_seconds", &p),
            done_1h: get("cc:pool_done_1h", &p),
            done_5h: get("cc:pool_done_5h", &p),
            pass_1h: get("cc:pool_pass_ratio_1h", &p),
            pass_5h: get("cc:pool_pass_ratio_5h", &p),
            done: get("cc:pool_done_24h", &p),
            usual: get("cc:pool_run_seconds_24h", &p),
            pass: get("cc:pool_pass_ratio_24h", &p),
            pass_level: Level::Neutral,
            machines: seats(
                running
                    .get(p.as_str())
                    .into_iter()
                    .flatten()
                    .map(|(h, n)| (h, *n)),
            ),
            pool: p,
        })
        .collect();
    out.extend(local_pool(infra, cc, alias));
    for p in &mut out {
        p.pass_level = pass_level(p.pass);
    }
    // `other` is the exporter's bucket for a job no kind's label names: a kind only while
    // something waits or runs there, since its few finished jobs say nothing to act on.
    out.retain(|p| {
        p.pool != OTHER_POOL
            || p.waiting.is_some_and(|w| w > 0.0)
            || p.running.is_some_and(|r| r > 0.0)
    });
    out.sort_by(|a, b| {
        b.waiting
            .unwrap_or(0.0)
            .total_cmp(&a.waiting.unwrap_or(0.0))
            .then_with(|| a.pool.cmp(&b.pool))
    });
    out
}

/// The kinds that are a row: every one the series or a running job names, Forgejo's while it
/// runs a job, and never the local gates, which `local_pool` shows.
fn kind_names(
    infra: &Infra,
    cc: &HashMap<String, f64>,
    running: &BTreeMap<String, BTreeMap<String, u32>>,
) -> BTreeSet<String> {
    let mut names = pool_names(cc);
    names.extend(running.keys().cloned());
    if crate::ci::forgejo_running(infra).is_some_and(|n| n > 0) {
        names.insert(crate::ci::FORGEJO_POOL.to_string());
    }
    // Prometheus carries the local gates as pool="gates" too; the row
    // `local_pool` adds is the one the table shows, so the series must not name a second.
    names.remove(LOCAL_POOL);
    names
}

/// Whether each kind's running count can be read. A running pod's kind comes from `job_kind`:
/// with pods running and no kind read, a count of 0 would be a guess, so the kinds read nothing.
/// So too with GitHub's own runners' jobs unread.
fn kinds_read(infra: &Infra) -> bool {
    let pods_running = infra.pods.iter().any(|p| p.running && !p.reserved);
    (!infra.pods.is_empty() || !infra.get("runners").is_empty())
        && (!pods_running || !infra.get("job_kind").is_empty())
        && !crate::ci::hosted_unread(infra)
}

/// The local gates as one pool over the machines running them: the ledger's
/// `cc:host_local_done_24h`, or a gate running now. None when no machine has run one.
fn local_pool(
    infra: &Infra,
    cc: &HashMap<String, f64>,
    alias: &HashMap<String, String>,
) -> Option<Pool> {
    let get = |rule: &str, k: &str| cc.get(&format!("{rule}/{k}")).copied();
    let mut local: BTreeSet<String> = cc
        .keys()
        .filter_map(|k| k.strip_prefix("cc:host_local_done_24h/").map(String::from))
        .collect();
    local.extend(
        infra
            .get("gates")
            .iter()
            .map(|g| infra::host(alias, g.label("host"))),
    );
    if local.is_empty() {
        return None;
    }
    let sum = |rule: &str| -> Option<f64> {
        let v: Vec<f64> = local.iter().filter_map(|h| get(rule, h)).collect();
        (!v.is_empty()).then(|| v.iter().sum())
    };
    // The day's pass rate over every machine's runs, each weighed by how many it ran.
    let (mut passed, mut ran) = (0.0, 0.0);
    for h in &local {
        if let (Some(p), Some(d)) = (
            get("cc:host_local_pass_ratio_24h", h),
            get("cc:host_local_done_24h", h),
        ) {
            passed += p * d;
            ran += d;
        }
    }
    // Running is the gates running now, on each machine; no series says how many wait.
    let mut gates: BTreeMap<String, u32> = BTreeMap::new();
    for g in infra.get("gates") {
        *gates
            .entry(infra::host(alias, g.label("host")))
            .or_default() += 1;
    }
    Some(Pool {
        pool: LOCAL_POOL.into(),
        running: Some(infra.get("gates").len() as f64),
        done: sum("cc:host_local_done_24h"),
        pass: (ran > 0.0).then(|| passed / ran),
        machines: seats(gates.iter().map(|(h, n)| (h, *n))),
        ..Default::default()
    })
}

/// Each machine's jobs of one kind running now, the most first, then by name.
fn seats<'a>(by_host: impl IntoIterator<Item = (&'a String, u32)>) -> Vec<Seat> {
    let mut out: Vec<Seat> = by_host
        .into_iter()
        .map(|(h, n)| Seat {
            host: h.clone(),
            running: n,
            link: Link::to(Kind::Machine, h),
        })
        .collect();
    out.sort_by(|a, b| b.running.cmp(&a.running).then_with(|| a.host.cmp(&b.host)));
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::table::View;
    use serde_json::{json, Value};

    /// The mac-mini's macOS slots read as units, 1 job = 1, and only its slot jobs take one; a
    /// CI node keeps its cores, and a machine with no slot has none (hc-1843).
    #[test]
    fn slot_units_count_one_unit_per_slot() {
        let mini = |busy, slot_busy, slots| Machine {
            host: "mac-mini".into(),
            busy,
            slot_busy,
            slots,
            ..Default::default()
        };
        let cells = |m: Machine| m.slot_units().map(|s| (s.units, s.taken_cell(), s.share));
        let row =
            |a: u32, b: &str, s: f64| -> Option<(u32, String, f64)> { Some((a, b.into(), s)) };
        assert_eq!(cells(mini(1, 1, 1)), row(1, "1 100%", 1.0));
        assert_eq!(cells(mini(0, 0, 2)), row(2, "0 0%", 0.0));
        assert_eq!(cells(mini(3, 1, 2)), row(2, "1 50%", 0.5));
        assert_eq!(cells(mini(0, 0, 0)), None);
        assert_eq!(mini(1, 1, 1).ci_share(), 1.0);
        let node = Machine {
            booked: Some(crate::jobpods::Booked {
                cpu: 2.0,
                cpu_alloc: 8.0,
                ..Default::default()
            }),
            ..mini(1, 1, 1)
        };
        assert_eq!(node.slot_units(), None);
        assert_eq!(node.ci_share(), 0.25);
    }

    /// `super::build` as `Infra::derive` calls it: after the CI board, whose rows say what runs.
    fn build(infra: &Infra) -> (Vec<Machine>, Vec<Pool>) {
        let mut i = infra.clone();
        i.ci = crate::ci::build(&i);
        super::build(&i)
    }

    /// Prometheus `/api/v1/query` answers, as `infra::prometheus` reads them.
    pub(crate) fn series(rows: Vec<Value>) -> Vec<Series> {
        let res: Vec<Value> = rows
            .into_iter()
            .map(|r| {
                let v = r["v"].as_str().unwrap_or("1").to_string();
                let mut m = r.clone();
                m.as_object_mut().unwrap().remove("v");
                json!({"metric": m, "value": [0, v]})
            })
            .collect();
        crate::prom::flatten(&json!({"status": "success", "data": {"result": res}})).unwrap()
    }

    /// Runners as the exporter writes them, `(host, name, state, kind, site)`: one roster row
    /// each, with no pool, and for a running one a `ci_runner_job` row saying the kind of job it
    /// runs. Replaces both.
    fn runners(i: &mut Infra, rows: &[(&str, &str, &str, &str, &str)]) {
        let (mut state, mut kind) = (vec![], vec![]);
        for (host, name, st, k, site) in rows {
            state.push(
                json!({"__name__": "github_runner_state", "host": host, "name": name,
                "state": st, "site": site, "v": "1"}),
            );
            if *st == "running" {
                kind.push(
                    json!({"__name__": "ci_runner_job", "runner": name, "kind": k, "v": "1"}),
                );
            }
        }
        i.instant.insert("runners", series(state));
        i.instant.insert("job_kind", series(kind));
    }

    /// The workstation as Prometheus names it and its runners by its hostname, a Pi with
    /// readings and no CI, and a mac-mini with a runner and no exporter.
    pub(crate) fn fleet() -> Infra {
        let mut i = Infra {
            ok: true,
            ..Default::default()
        };
        let cc = |name: &str, k: &str, id: &str, v: &str| json!({"__name__": name, k: id, "v": v});
        i.instant.insert(
            "cc",
            series(vec![
                cc("cc:host_cores", "host", "workstation", "24"),
                cc("cc:host_cpu_busy_ratio", "host", "workstation", "0.62"),
                cc("cc:host_temp_c", "host", "workstation", "71"),
                cc("cc:host_local_done_24h", "host", "workstation", "4"),
                cc("cc:host_local_pass_ratio_24h", "host", "workstation", "0.5"),
                cc("cc:host_cores", "host", "raspberrypi", "4"),
                cc("cc:host_cpu_busy_ratio", "host", "raspberrypi", "0.05"),
                cc("cc:pool_slots", "pool", "unity", "3"),
                cc("cc:pool_waiting", "pool", "unity", "2"),
                cc("cc:pool_oldest_wait_seconds", "pool", "unity", "900"),
                cc("cc:pool_run_seconds_24h", "pool", "unity", "420"),
                cc("cc:pool_slots", "pool", "macos", "1"),
                cc("cc:pool_waiting", "pool", "macos", "0"),
            ]),
        );
        i.instant.insert(
            "uname",
            series(vec![
                json!({"host": "workstation", "nodename": "cachyos-x8664-main"}),
                json!({"host": "raspberrypi", "nodename": "raspberrypi"}),
            ]),
        );
        runners(
            &mut i,
            &[
                (
                    "cachyos-x8664-main",
                    "ws-unity-1",
                    "running",
                    "unity",
                    "home",
                ),
                ("cachyos-x8664-main", "ws-unity-2", "idle", "unity", "home"),
                ("mac-mini", "mini-1", "idle", "macos", "home"),
            ],
        );
        i
    }

    fn machine<'a>(ms: &'a [Machine], h: &str) -> &'a Machine {
        ms.iter()
            .find(|m| m.host == h)
            .unwrap_or_else(|| panic!("no {h}"))
    }

    /// Read at `at`, each host booted its seconds before it (the `boot` query).
    pub(crate) fn booted(i: &mut Infra, at: u64, rows: &[(&str, u64)]) {
        i.at = at;
        let boots = rows
            .iter()
            .map(|(h, ago)| json!({"host": h, "v": (at - ago).to_string()}))
            .collect();
        i.instant.insert("boot", series(boots));
    }

    #[test]
    fn a_ci_machine_booted_within_a_day_says_it_rebooted() {
        let mut f = fleet();
        booted(
            &mut f,
            100_000,
            &[("workstation", 300), ("raspberrypi", 300)],
        );
        let (ms, _) = build(&f);
        assert_eq!(
            machine(&ms, "workstation")
                .rebooted
                .as_ref()
                .map(Shown::text),
            Some("rebooted 5m ago")
        );
        // The Pi runs no CI, so its boot cut no job.
        assert_eq!(machine(&ms, "raspberrypi").rebooted, None);
        booted(
            &mut f,
            100_000,
            &[("workstation", REBOOTED_WITHIN as u64 + 1)],
        );
        let (ms, _) = build(&f);
        assert_eq!(machine(&ms, "workstation").rebooted, None, "a day old");
    }

    #[test]
    fn a_runner_by_hostname_joins_the_machine_prometheus_names() {
        let (ms, _) = build(&fleet());
        assert!(!ms.iter().any(|m| m.host == "cachyos-x8664-main"));
        let ws = machine(&ms, "workstation");
        assert_eq!(ws.site, "local");
        assert_eq!(ws.state, "up");
        // One running runner and one idle; a local gate is no slot.
        assert_eq!((ws.busy, ws.slots, ws.off), (1, 2, 0));
        assert_eq!(ws.running, ["[unity]"], "an idle slot says nothing");
        // A standing Forgejo seat is a slot of its own; its job says forgejo, the kind the
        // exporter gives a busy Forgejo seat.
        let mut f = fleet();
        let mut rows = f.get("runners").to_vec();
        rows.extend(series(vec![json!({"__name__": "github_runner_state",
            "host": "cachyos-x8664-main", "name": "ws-unity-2-forgejo", "state": "running",
            "site": "local", "forge": "forgejo", "v": "1"})]));
        f.instant.insert("runners", rows);
        f.instant.get_mut("job_kind").unwrap().extend(series(vec![json!({
            "__name__": "ci_runner_job", "runner": "ws-unity-2-forgejo", "kind": "forgejo", "v": "1"})]));
        let (ms, _) = build(&f);
        let ws = machine(&ms, "workstation");
        assert_eq!(ws.running, ["[forgejo]", "[unity]"]);
        assert_eq!((ws.busy, ws.slots), (2, 3));
        // The seat idle is a slot like any other, so busy/slots agrees and it runs nothing.
        let mut rows = f.get("runners").to_vec();
        rows.retain(|s| s.label("name") != "ws-unity-2-forgejo");
        rows.extend(series(vec![json!({"__name__": "github_runner_state",
            "host": "cachyos-x8664-main", "name": "ws-unity-2-forgejo", "state": "idle",
            "site": "local", "forge": "forgejo", "v": "1"})]));
        f.instant.insert("runners", rows);
        let (ms, _) = build(&f);
        let ws = machine(&ms, "workstation");
        assert_eq!(ws.running, ["[unity]"]);
        assert_eq!((ws.busy, ws.slots), (1, 3));
        // A host that names itself is no alias.
        assert_eq!(machine(&ms, "raspberrypi").state, "up");
    }

    /// Each runner is one slot of its machine, and what it does is the kind it runs.
    #[test]
    fn each_runner_is_one_slot_of_its_machine() {
        let mut i = fleet();
        runners(
            &mut i,
            &[
                ("ms-a2", "ms-a2-heavy-1", "idle", "heavy", "local"),
                ("ms-a2", "ms-a2-unity-pool-1", "running", "unity", "local"),
                ("ms-a2", "ms-a2-light-1", "idle", "light", "local"),
            ],
        );
        let cc = |pool: &str| json!({"__name__": "cc:pool_slots", "pool": pool, "v": "1"});
        i.instant
            .insert("cc", series(vec![cc("heavy"), cc("light"), cc("unity")]));
        let (ms, pools) = build(&i);
        let m = machine(&ms, "ms-a2");
        assert_eq!((m.busy, m.slots), (1, 3));
        assert_eq!(m.running, ["[unity]"]);
        let running: Vec<(&str, Option<f64>)> =
            pools.iter().map(|p| (p.pool.as_str(), p.running)).collect();
        assert_eq!(
            running,
            [
                ("heavy", Some(0.0)),
                ("light", Some(0.0)),
                ("unity", Some(1.0))
            ]
        );
    }

    #[test]
    fn a_cloud_runner_and_a_host_without_an_exporter_still_get_a_row() {
        let mut f = fleet();
        let mut rows = f.get("runners").to_vec();
        rows.extend(series(vec![json!({"__name__": "github_runner_state",
            "host": "aws-burst-1", "name": "burst-1", "state": "offline", "site": "cloud", "v": "1"})]));
        f.instant.insert("runners", rows);
        // An offline runner is on the Down list, its machine's off.
        f.down = series(vec![json!({"__name__": "github_runner_state",
            "host": "aws-burst-1", "name": "burst-1", "state": "offline", "v": "1"})]);
        let (ms, _) = build(&f);
        let burst = machine(&ms, "aws-burst-1");
        assert_eq!(
            (burst.site.as_str(), burst.state.as_str()),
            ("cloud", NO_DATA)
        );
        assert_eq!((burst.busy, burst.slots, burst.off), (0, 0, 1));
        let mini = machine(&ms, "mac-mini");
        assert_eq!(mini.state, NO_DATA);
        assert!(mini.running.is_empty());
        // CI carriers first, the busiest of them first; the Pi last.
        let order: Vec<&str> = ms.iter().map(|m| m.host.as_str()).collect();
        assert_eq!(
            order,
            ["workstation", "mac-mini", "raspberrypi", "aws-burst-1"]
        );
    }

    #[test]
    fn a_gate_is_no_slot() {
        let mut i = fleet();
        let gate = json!({"__name__": "cc:host_local_gate", "host": "raspberrypi", "v": "5"});
        i.instant.insert("gates", series(vec![gate]));
        let (ms, pools) = build(&i);
        let pi = machine(&ms, "raspberrypi");
        assert_eq!((pi.busy, pi.slots), (0, 0));
        let local = pools.iter().find(|p| p.pool == LOCAL_POOL).unwrap();
        assert_eq!(local.running, Some(1.0));
        assert_eq!(local.val("machines"), Val::word("raspberrypi 1"));
    }

    #[test]
    fn the_machine_table_has_its_chips_facets_and_links() {
        let mut f = fleet();
        let mut rows = f.get("runners").to_vec();
        rows.extend(series(vec![json!({"__name__": "github_runner_state",
            "host": "aws-burst-1", "name": "burst-1", "state": "offline", "site": "cloud", "v": "1"})]));
        f.instant.insert("runners", rows);
        let (ms, _) = build(&f);
        let (rows, s) = View::new::<Machine>("", "", "", "").summary(&ms);
        assert_eq!(rows.len(), 4);
        let chip = |n: &str| s.states.iter().find(|c| c.state == n).map(|c| c.n);
        assert_eq!(chip("busy"), Some(1));
        assert_eq!(chip("idle"), Some(1));
        assert_eq!(chip(NO_DATA), Some(2));
        assert_eq!(chip("cloud"), Some(1));
        assert!(s.states.iter().all(|c| c.state != "governed"));
        let facet = |k: &str| -> Vec<String> {
            let f = s.facets.iter().find(|f| f.key == k).unwrap();
            f.values.iter().map(|v| v.facet_value.clone()).collect()
        };
        assert_eq!(facet("state"), [NO_DATA, "up"]);
        assert!(s
            .facets
            .iter()
            .all(|f| f.key != "where" && f.key != "pools"));
        assert_eq!(s.links[0]["machine"], "#infra/machines/workstation");
        let (cloud, _) = View::new::<Machine>("", "cloud", "", "").summary(&ms);
        assert_eq!(
            cloud.iter().map(|m| m.host.as_str()).collect::<Vec<_>>(),
            ["aws-burst-1"]
        );
        let (found, _) = View::new::<Machine>("unity", "", "", "").summary(&ms);
        assert_eq!(found.len(), 1);
    }

    #[test]
    fn space_is_short_with_one_unit_when_both_share_it() {
        let g = 1024f64.powi(3);
        let m = |u: Option<f64>, t: Option<f64>, d: Option<f64>| Machine {
            mem_used: u,
            mem_total: t,
            disk_avail: d,
            ..Default::default()
        };
        assert_eq!(
            m(Some(12.0 * g), Some(60.0 * g), Some(1536.0 * g)).space(),
            "12/60G 1.5T free"
        );
        assert_eq!(m(None, None, Some(482.0 * g)).space(), "482G free");
        assert_eq!(m(None, None, None).space(), NO_DATA);
    }

    #[test]
    fn a_machine_row_judges_each_cell_once() {
        let calm = Machine {
            cpu: Some(0.5),
            mem: Some(0.5),
            load: Some(3.0),
            cores: Some(4.0),
            temp: Some(60.0),
            disk: Some(0.5),
            ..Machine::default()
        };
        assert_eq!(calm.levels(), Levels::default());
        let hot = Machine {
            cpu: Some(0.95),
            mem: Some(0.9),
            load: Some(6.1),
            temp: Some(85.0),
            disk: Some(0.15),
            off: 1,
            ..calm.clone()
        };
        let l = hot.levels();
        assert_eq!(
            [l.cpu, l.mem, l.load, l.temp, l.disk, l.booked],
            [Level::Warn; 6]
        );
        let full = Machine {
            disk: Some(0.09),
            ..calm.clone()
        };
        assert_eq!(full.levels().disk, Level::Bad);
        // No disk reading: amber for a cloud host nothing scrapes, muted for any other.
        let none = Machine {
            disk: None,
            ..calm.clone()
        };
        assert_eq!(none.levels().disk, Level::Neutral);
        let cloud = Machine {
            site: "cloud".into(),
            ..none
        };
        assert_eq!(cloud.levels().disk, Level::Warn);
    }

    #[test]
    fn a_built_row_carries_its_levels_and_a_pool_its_pass_hue() {
        let mut i = fleet();
        i.derive();
        assert!(i.machines.iter().all(|m| m.level == m.levels()));
        assert!(i.pools.iter().all(|p| p.pass_level == pass_level(p.pass)));
    }

    #[test]
    fn a_machine_search_finds_the_job_it_will_take_next() {
        let m = Machine {
            host: "razer".into(),
            next: Some(crate::ci::Next {
                job: "Checks (web)".into(),
                repo: "app".into(),
                n: 1,
                wait: 300,
            }),
            ..Machine::default()
        };
        assert!(m.text().contains("checks (web)"));
        assert!(m.text().contains("app"));
    }

    #[test]
    fn pools_list_the_longest_queue_first_with_the_local_gates_as_one() {
        let mut i = fleet();
        let gate = json!({"__name__": "cc:host_local_gate", "host": "workstation",
            "worktree": "unity-core-playground", "v": "60"});
        i.instant.insert("gates", series(vec![gate]));
        // The rules also record the gates as a pool: that must not add a second gates row.
        let cc = |name: &str, v: &str| json!({"__name__": name, "pool": LOCAL_POOL, "v": v});
        i.instant
            .get_mut("cc")
            .unwrap()
            .extend(series(vec![cc("cc:pool_waiting", "0")]));
        let (_, ps) = build(&i);
        let names: Vec<&str> = ps.iter().map(|p| p.pool.as_str()).collect();
        assert_eq!(names, ["unity", LOCAL_POOL, "macos"]);
        let seats = |p: &Pool| p.val("machines");
        // ws-unity-1 runs a unity job; the idle ws-unity-2 runs none.
        assert_eq!(seats(&ps[0]), Val::word("workstation 1"));
        let local = &ps[1];
        assert_eq!(seats(local), Val::word("workstation 1"));
        assert_eq!(
            (local.running, local.waiting, local.pass),
            (Some(1.0), None, Some(0.5))
        );
        // Only unity waits: the local gates read no waiting.
        let (rows, s) = View::new::<Pool>("", "waiting", "", "").summary(&ps);
        assert_eq!(rows.len(), 1);
        assert_eq!(s.links[0]["pool"], "#infra/pools/unity");
    }

    /// Unity builds at `maxRunners` 0 read `other 19` with no word that none could start.
    /// The exporter names the set by its kind and gives it 0 slots, so its row says it is off.
    #[test]
    fn a_kind_with_no_slots_says_off_and_its_waiting_jobs_never_start() {
        let mut i = fleet();
        let cc = |name: &str, pool: &str, v: &str| json!({"__name__": name, "pool": pool, "v": v});
        i.instant.get_mut("cc").unwrap().extend(series(vec![
            cc("cc:pool_slots", "unity-build", "0"),
            cc("cc:pool_waiting", "unity-build", "19"),
        ]));
        let (_, ps) = build(&i);
        let names: Vec<&str> = ps.iter().map(|p| p.pool.as_str()).collect();
        assert_eq!(names, ["unity-build", "unity", LOCAL_POOL, "macos"]);
        let off = &ps[0];
        assert!(off.off());
        assert_eq!(off.val("running"), Val::word("off"));
        assert_eq!(off.val("waiting"), Val::Num(19.0));
        assert_eq!(
            off.val("machines"),
            Val::word("off, its 19 waiting jobs never start")
        );
        // A kind with slots, or one that still runs a job, is not off; nor is one with no series.
        assert!(ps[1..].iter().all(|p| !p.off()));
        assert_eq!(ps[1].val("running"), Val::Num(1.0));
        let busy = Pool {
            slots: Some(0.0),
            running: Some(2.0),
            ..Default::default()
        };
        assert!(!busy.off());
        assert!(!Pool::default().off());
        let idle = Pool {
            slots: Some(0.0),
            running: Some(0.0),
            ..Default::default()
        };
        assert_eq!(idle.off_line().as_deref(), Some("off"));
    }

    /// A kind's state word, its phone card's pill: off first, then waiting, then running.
    #[test]
    fn a_kind_says_one_state_word() {
        let p = |slots, running, waiting| Pool {
            slots,
            running,
            waiting,
            ..Default::default()
        };
        assert_eq!(p(Some(0.0), Some(0.0), Some(4.0)).state(), "off");
        assert_eq!(p(Some(2.0), Some(1.0), Some(4.0)).state(), "waiting");
        assert_eq!(p(Some(2.0), Some(1.0), Some(0.0)).state(), "running");
        assert_eq!(p(Some(2.0), Some(0.0), None).state(), "idle");
        assert_eq!(p(None, None, None).state(), NO_DATA);
        assert_eq!(p(None, None, None).val("state"), Val::word(NO_DATA));
    }

    /// A kind's running and machines are its own jobs now: job pods by the kind their runner
    /// reports, and busy fixed slots by the kind they run. A pod with no job yet, a reservation
    /// pod and an idle slot count for no kind.
    #[test]
    fn a_kind_counts_its_own_jobs_running_by_machine() {
        let mut i = fleet();
        let cc = |name: &str, pool: &str, v: &str| json!({"__name__": name, "pool": pool, "v": v});
        i.instant.insert(
            "cc",
            series(vec![
                cc("cc:pool_waiting", "light", "4"),
                cc("cc:pool_run_seconds_24h", "light", "240"),
                cc("cc:pool_waiting", "heavy", "0"),
                cc("cc:pool_waiting", "macos", "0"),
            ]),
        );
        runners(
            &mut i,
            &[
                ("mac-mini", "mini-1", "running", "macos", "home"),
                ("mac-mini", "mini-2", "idle", "macos", "home"),
            ],
        );
        let pod = |name: &str, node: &str, running: bool, reserved: bool| crate::jobpods::JobPod {
            pod: name.into(),
            kind: "arc-org-light".into(),
            node: node.into(),
            running,
            reserved,
            ..Default::default()
        };
        i.pods = vec![
            pod("light-a", "b", true, false),
            pod("light-b", "b", true, false),
            pod("light-c", "a", true, false),
            pod("starting", "a", true, false),
            pod("placed", "a", false, false),
            pod("hold", "a", true, true),
        ];
        let kinds = i.get("job_kind").to_vec();
        let mut kinds = kinds;
        kinds.extend(series(
            ["light-a", "light-b", "light-c", "placed", "hold"]
                .iter()
                .map(|r| json!({"__name__": "ci_runner_job", "runner": r, "kind": "light", "v": "1"}))
                .collect(),
        ));
        i.instant.insert("job_kind", kinds);
        let (_, ps) = build(&i);
        let kind = |k: &str| ps.iter().find(|p| p.pool == k).unwrap();
        let light = kind("light");
        assert_eq!(light.running, Some(3.0));
        assert_eq!(light.val("machines"), Val::word("b 2, a 1"), "most first");
        // How long one usually runs is the exporter's median; a kind it has none for reads none.
        assert_eq!(
            (light.val("usual"), kind("heavy").usual),
            (Val::Num(240.0), None)
        );
        assert_eq!(
            (kind("heavy").running, kind("heavy").val("machines")),
            (Some(0.0), Val::word(""))
        );
        assert_eq!(kind("macos").val("machines"), Val::word("mac-mini 1"));
        assert_eq!(kind("macos").running, Some(1.0));
        assert_eq!(
            serde_json::to_value(&light.machines[0]).unwrap()["href"],
            "#infra/machines/b",
            "each machine opens its page"
        );
        // Pods running and no job kind read: no count standing in for one.
        let mut blind = i.clone();
        blind.instant.remove("job_kind");
        let (_, ps) = build(&blind);
        assert!(ps
            .iter()
            .filter(|p| p.pool != LOCAL_POOL)
            .all(|p| p.running.is_none()));
        // Nothing read: no count standing in for one.
        let mut none = i.clone();
        none.pods.clear();
        none.instant.remove("runners");
        let (_, ps) = build(&none);
        assert!(ps
            .iter()
            .filter(|p| p.pool != LOCAL_POOL)
            .all(|p| p.running.is_none()));
    }
}
