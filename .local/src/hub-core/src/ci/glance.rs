//! What CI is doing at a glance (`Glance`): the ci status, the jobs running, the machines, the job kinds,
//! the runners down and the long runs.

use super::*;

/// Waiting groups the glance names under NEXT.
const NEXT: usize = 5;

/// One kind of CI job: unity, unity-build, light, heavy, personal, forgejo, macos or gates (the
/// local Unity gates), with its jobs running, its queue and its last day. A job on GitHub's own
/// runners counts in its kind.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct JobKind {
    pub kind: String,
    pub running: Option<f64>,
    pub waiting: Option<f64>,
    /// Seconds the oldest waiting job has waited.
    pub oldest: Option<f64>,
    /// Finished in the last hour and five hours (`Pool::done_1h`).
    pub done_1h: Option<f64>,
    pub done_5h: Option<f64>,
    pub done: Option<f64>,
    /// Seconds one of its finished jobs usually runs (`Pool::usual`).
    pub usual: Option<f64>,
    pub pass: Option<f64>,
}

/// One CI machine: the CPU and memory every pod placed there requests against allocatable, its
/// real CPU use,
/// the jobs running on it by kind, the oldest waiting job that fits it, and its load.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct Host {
    pub host: String,
    /// `Machine::state`: `up`, or `NotReady`, `quarantined`, `cordoned` for a node that takes no job.
    pub state: String,
    /// Jobs running there (`Machine::busy`).
    pub busy: u32,
    /// What every pod placed there requests (`Machine::booked`): job pods, the build-slot hold and
    /// other namespaces' pods. None for a machine that is no CI node (an
    /// old Unity slot host until hc-954).
    pub booked: Option<Booked>,
    /// Its CPU busy share (`Machine::cpu`).
    pub cpu: Option<f64>,
    /// What runs there, one line per run (`work_by_host`).
    pub work: Vec<Work>,
    /// The oldest waiting job that fits it (`Machine::next`).
    pub next: Option<Next>,
    /// 1-minute load per core (`Machine::load` over `cores`); the chip paints the row red past
    /// its hot ratio. None when either reading is missing.
    pub load: Option<f64>,
}

/// Runners down on one machine, by state.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct Down {
    pub host: String,
    pub state: String,
    pub n: u32,
}

/// A job running past `LONG_RUN_SECS`.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct Long {
    /// `ms-a2 Multi game#2210`.
    pub what: crate::display::Shown,
    pub ran: i64,
}

/// A part of the ci domain's status (`cc:component_status{domain="ci"}`).
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Part {
    /// The component label of `cc:component_status`.
    #[serde(rename = "name")]
    pub component: String,
    pub level: Level,
}

/// What CI is doing at a glance, the same on the waybar hover (`hub ci --json`), the Infra
/// tab's CI head and agent-web's: the ci status, the jobs running, what they book of the CI
/// nodes, the queue and the pods waiting for room, the last day, one row per job kind and per CI
/// machine, and the runners down.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct Glance {
    /// `cc:domain_status{domain="ci"}`: the whole domain, queue waits and pass rate too. The
    /// System health strip and agent-web's CI RUNNING tile read it (ar-5013); the phone's CI row
    /// reads `alert`.
    pub level: Level,
    /// The one CI alert: Red while a runner is down (`Infra::runners_down`) or a queued job has
    /// no online runner that can take it (`Ci::red`), Nodata with no runner read, else Ok. Queue
    /// depth, drain and pass rate are information, never this.
    pub alert: Level,
    /// Runners up (`Infra::runners_up`) of the roster: up plus the ones down.
    pub up: u32,
    pub expected: u32,
    pub parts: Vec<Part>,
    /// `Infra::feed`: why runner rows may be missing.
    pub feed: Option<Shown>,
    /// `Infra::unread`: a GitHub read failed, so `busy` and `queued` are not counts; a one-line
    /// surface (the waybar) prints this in their place.
    pub unread: Option<Shown>,
    /// Jobs running now: the Job kinds rows' `running` summed, so the head and the table agree.
    pub busy: u32,
    /// The first waiting groups (`Ci::queue`, oldest first), with where and about when each
    /// starts: the hover's NEXT.
    pub next: Vec<Queued>,
    /// Waiting jobs over every kind: the sum of the Job kinds rows, so the head and the table agree.
    pub queued: u32,
    pub oldest: Option<f64>,
    /// Jobs finished in the last day, and their pass share weighed by each kind's count.
    pub done: u32,
    /// Jobs finished in the last hour and five hours, summed over the kinds that report the
    /// window; None until one does, so a head never prints a 0 for a window nobody measured.
    pub done_1h: Option<u32>,
    pub done_5h: Option<u32>,
    /// Passed of passed and failed in the last hour and five hours, each kind's
    /// (`Pool::pass_1h`) weighed by its count in the window, as `pass` is over the day.
    pub pass_1h: Option<f64>,
    pub pass_5h: Option<f64>,
    pub pass: Option<f64>,
    pub kinds: Vec<JobKind>,
    /// Every CI node, and any other machine running a job, the most booked first.
    pub machines: Vec<Host>,
    pub down: Vec<Down>,
    pub long: Vec<Long>,
    /// The CI pool in units over the CI machine rows (`jobpods::units`): total, taken by kind,
    /// free and real use, with the words every surface prints. None with no CI node read.
    pub units: Option<Units>,
    /// Job pods no node has taken, by kind, size and tree (`jobpods::pending`).
    pub pending: Vec<Pending>,
    /// Workflow runs running and waiting on GitHub (`runs`); None until the exporter reports them.
    pub runs: Option<Runs>,
    /// When the queue drains at the last hour's pace (`drain`); None with nothing waiting.
    pub drain: Option<Drain>,
    /// Cores the CI nodes use of the cores they have: the real CPU beside `units`' booked.
    pub cpu: Option<Cpu>,
    /// Forgejo pods polling for a job (`idle`): booked, running no job, and no `starting` pod.
    pub idle: Option<u32>,
    /// The runs waiting, oldest first (`waiting_runs`), and how many more there are than listed.
    pub waiting: Vec<WaitRun>,
    pub waiting_more: u32,
    /// The Unity pool's jobs running of what its trees let it run (`unity`).
    pub unity: Option<Unity>,
    /// GitHub's own runners' jobs running now, by repo (`hosted`).
    pub hosted: Vec<Hosted>,
    /// The head line and the waiting line, worded once (`head`, `pending_line`) for the
    /// surfaces that only draw them: agent-web reads these, never rebuilds them.
    pub head: Shown,
    pub pending_line: Option<Shown>,
}

impl Glance {
    /// The ci level, `feed` (the pods and GitHub line) and `unread` (the bar's words), before
    /// `glance` fills the counts.
    fn begin(infra: &Infra, v: &HashMap<String, f64>) -> Glance {
        Glance {
            level: Level::of(v.get("cc:domain_status/ci").copied()),
            feed: infra.ci_feed().map(|f| Shown::note(&f)),
            unread: infra.unread().map(|u| Shown::note(&u)),
            ..Default::default()
        }
    }
}

/// CPU the CI nodes use of the cores they have, from the node readings (`Machine::cpu`, `cores`).
#[derive(Serialize, Default, Clone, Copy, Debug, PartialEq)]
pub struct Cpu {
    pub used: f64,
    pub cores: f64,
}

impl Cpu {
    /// `91/144 cores (63%)`.
    pub fn line(&self) -> String {
        format!(
            "{:.0}/{:.0} cores ({:.0}%)",
            self.used,
            self.cores,
            self.used / self.cores * 100.0
        )
    }
}

/// With the CI job pods unread (`Infra::pods_unread`), an ARC runner keeps the exporter's host
/// (unknown, arc, arc-<set>): its jobs go on one last row that says so, never a machine of that
/// name, and no machine shows a taken cell nor the pool its units, which other namespaces' pods
/// alone would make read near empty.
fn unread_rows(infra: &Infra, g: &mut Glance) {
    if infra.pods_unread().is_none() {
        return;
    }
    g.units = None;
    let mut cluster = Host {
        host: "cluster (pods unread)".into(),
        state: "up".into(),
        ..Default::default()
    };
    g.machines.retain_mut(|h| {
        h.booked = None;
        if !crate::infra::ephemeral_host(&h.host) {
            return true;
        }
        cluster.busy += h.busy;
        cluster.work.append(&mut h.work);
        false
    });
    if cluster.busy > 0 || !cluster.work.is_empty() {
        g.machines.push(cluster);
    }
}

/// The glance, from the board `infra` has built (`Infra::derive`): its machines and pools.
/// Jobs running by the machine rows (GitHub's own runners are one, `HOSTED`) and the local
/// gates: the head's count when a kind cannot read its own.
fn machine_busy(infra: &Infra) -> u32 {
    let gates = infra
        .pools
        .iter()
        .find(|p| p.pool == crate::machines::LOCAL_POOL)
        .and_then(|p| p.running)
        .unwrap_or(0.0) as u32;
    infra.machines.iter().map(|m| m.busy).sum::<u32>() + gates
}

pub fn glance(infra: &Infra) -> Glance {
    let v = infra.cc_values();
    let mut g = Glance::begin(infra, &v);
    glance_pools(infra, &mut g);
    glance_counts(infra, &mut g);
    g.pending = waiting_pods(infra);
    glance_machines(infra, &mut g);
    g.runs = runs(infra);
    g.drain = drain(infra);
    g.idle = idle(infra);
    (g.waiting, g.waiting_more) = waiting_runs(infra, &infra.ci.rows);
    g.next = infra.ci.queue.iter().take(NEXT).cloned().collect();
    glance_runners(infra, &mut g);
    g.long = long_runs(infra);
    g.unity = unity(infra);
    g.hosted = hosted(infra);
    g.word();
    g
}

fn glance_pools(infra: &Infra, g: &mut Glance) {
    for s in infra.get("cc") {
        if s.label("__name__") == "cc:component_status" && s.label("domain") == "ci" {
            g.parts.push(Part {
                component: s.label("component").into(),
                level: Level::of(s.value),
            });
        }
    }
    g.parts.sort_by(|a, b| a.component.cmp(&b.component));
    for p in &infra.pools {
        g.queued += p.waiting.unwrap_or(0.0) as u32;
        if let Some(o) = p.oldest.filter(|_| p.waiting.unwrap_or(0.0) > 0.0) {
            g.oldest = Some(g.oldest.map_or(o, |x| x.max(o)));
        }
        let done = p.done.unwrap_or(0.0);
        g.done += done as u32;
        g.kinds.push(JobKind {
            kind: p.pool.clone(),
            running: p.running,
            waiting: p.waiting,
            oldest: p.oldest,
            done_1h: p.done_1h,
            done_5h: p.done_5h,
            done: p.done,
            usual: p.usual,
            pass: p.pass,
        });
    }
    let window = |f: fn(&crate::machines::Pool) -> Option<f64>| {
        let n: Vec<f64> = infra.pools.iter().filter_map(f).collect();
        (!n.is_empty()).then(|| n.iter().sum::<f64>() as u32)
    };
    (g.done_1h, g.done_5h) = (window(|p| p.done_1h), window(|p| p.done_5h));
}

fn glance_counts(infra: &Infra, g: &mut Glance) {
    // One running count: the kinds' own, so the head can never differ from the table under it.
    // A kind that cannot read its jobs (pods running and no `job_kind` read) leaves the machine
    // rows' own count, beside the local gates, so the head never reads 0 over rows that show jobs.
    g.busy = if infra.pools.iter().any(|p| p.running.is_none()) {
        machine_busy(infra)
    } else {
        infra.pools.iter().filter_map(|p| p.running).sum::<f64>() as u32
    };
    type Read = fn(&crate::machines::Pool) -> Option<f64>;
    let pass_in = |done: Read, pass: Read| {
        let (mut passed, mut ran) = (0.0, 0.0);
        for (d, r) in infra.pools.iter().filter_map(|p| done(p).zip(pass(p))) {
            passed += r * d;
            ran += d;
        }
        (ran > 0.0).then(|| passed / ran)
    };
    g.pass = pass_in(|p| p.done, |p| p.pass);
    g.pass_1h = pass_in(|p| p.done_1h, |p| p.pass_1h);
    g.pass_5h = pass_in(|p| p.done_5h, |p| p.pass_5h);
}

fn glance_machines(infra: &Infra, g: &mut Glance) {
    let mut work = work_by_host(infra.ci.rows.iter().chain(&starting(infra)));
    let mut ci_nodes: BTreeMap<String, Booked> = BTreeMap::new();
    // Busy cores and cores over the CI nodes; None once one has no reading.
    let (mut real, mut cores) = (Some(0.0), Some(0.0));
    for m in &infra.machines {
        if m.booked.is_none() && m.busy + m.slots == 0 && m.running.is_empty() {
            continue;
        }
        if let Some(b) = m.booked.filter(Booked::on_ci) {
            ci_nodes.insert(m.host.clone(), b);
            real = real.zip(m.cpu.zip(m.cores)).map(|(r, (c, n))| r + c * n);
            cores = cores.zip(m.cores).map(|(t, n)| t + n);
        }
        g.machines.push(Host {
            host: m.host.clone(),
            state: m.state.clone(),
            busy: m.busy,
            booked: m.booked,
            cpu: m.cpu,
            work: super::github_hosted::work_of(&mut work, infra, &m.host),
            next: m.next.clone(),
            load: m
                .load
                .zip(m.cores)
                .filter(|(_, c)| *c > 0.0)
                .map(|(l, c)| l / c),
        });
    }
    let share = |h: &Host| h.booked.map_or(-1.0, |b| b.share());
    g.machines.sort_by(|a, b| {
        share(b)
            .total_cmp(&share(a))
            .then_with(|| b.busy.cmp(&a.busy))
            .then_with(|| a.host.cmp(&b.host))
    });
    g.units = crate::jobpods::units(&ci_nodes, &infra.pods, real);
    g.cpu = real
        .zip(cores)
        .filter(|(_, n)| !ci_nodes.is_empty() && *n > 0.0)
        .map(|(used, cores)| Cpu { used, cores });
    unread_rows(infra, g);
    if g.units.is_none() {
        g.cpu = None;
    }
}

fn glance_runners(infra: &Infra, g: &mut Glance) {
    let alias = infra.aliases();
    let mut down: BTreeMap<(String, String), u32> = BTreeMap::new();
    for s in &infra.down {
        *down
            .entry((
                crate::infra::host(&alias, s.label("host")),
                s.label("state").into(),
            ))
            .or_default() += 1;
    }
    g.down = down
        .into_iter()
        .map(|((host, state), n)| Down { host, state, n })
        .collect();
    g.up = infra.runners_up();
    g.expected = g.up + infra.down.len() as u32;
    g.alert = if !infra.down.is_empty() || !infra.ci.red.is_empty() {
        Level::Red
    } else if g.expected == 0 {
        Level::Nodata
    } else {
        Level::Ok
    };
}

/// The busy runs past `LONG_RUN_SECS`, the longest first.
fn long_runs(infra: &Infra) -> Vec<Long> {
    let mut long: Vec<Long> = infra
        .ci
        .rows
        .iter()
        .filter(|r| r.state == "busy" && r.ran.is_some_and(|t| t > LONG_RUN_SECS))
        .map(|r| Long {
            what: Shown::note(
                &[r.host.as_str(), r.job.as_str(), &r.reference()]
                    .into_iter()
                    .filter(|x| !x.is_empty())
                    .collect::<Vec<_>>()
                    .join(" "),
            ),
            ran: r.ran.unwrap_or(0),
        })
        .collect();
    long.sort_by_key(|a| std::cmp::Reverse(a.ran));
    long
}

/// The pool the exporter files Forgejo jobs under.
pub const FORGEJO_POOL: &str = "forgejo";

/// The Forgejo pool's jobs running now (`github_pool_jobs_running`), None until it reports.
pub fn forgejo_running(infra: &Infra) -> Option<u32> {
    let rows: Vec<&Series> = infra
        .get("pool_running")
        .iter()
        .filter(|s| s.label("pool") == FORGEJO_POOL)
        .collect();
    (!rows.is_empty()).then(|| rows.iter().filter_map(|s| s.value).sum::<f64>() as u32)
}

/// Forgejo pods running with no job: the pods the cluster runs less the jobs Forgejo says run.
/// None while either is unread, so a pod is never called idle on a guess.
fn idle(infra: &Infra) -> Option<u32> {
    let busy = forgejo_running(infra)?;
    let pods = infra
        .pods
        .iter()
        .filter(|p| p.running && !p.reserved && p.kind == crate::jobpods::FORGEJO_POD)
        .count() as u32;
    Some(pods.saturating_sub(busy))
}
