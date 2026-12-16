//! The infra board's questions to Prometheus, asked once for both surfaces: the `hub`
//! TUI's Infra tab (and Home's health line) and agent-web's Infra tab. Both read the `cc:*` recording rules (home-config
//! `apps/monitoring/prometheus-rules-command-center.yaml`) and the runner-exporter series, as
//! Grafana's kb-command-center does, so none of them judges anything itself. Alertmanager is
//! asked in the same gather (`alertmanager::read`), so the Alerts tab's rules ride this cadence.

use std::collections::{BTreeMap, HashMap};

use serde::Serialize;

use crate::alertmanager::{self, Firing};
use crate::ci::{self, Ci};
use crate::display::Shown;
use crate::home::{Chip, Level, ALWAYS, DOMAINS};
use crate::jobpods::{self, JobPod};
use crate::machines::{self, Machine, Pool};

use crate::prom::{self, Series, W};
use crate::workload::{self, Space};

/// Keeps a machine's run ledger series only while its textfile is fresh, as `cc:host_local_done_24h`.
const LOCAL_FRESH: &str =
    r#"and on (instance) (time() - node_textfile_mtime_seconds{file=~".*fleet_local.prom"} < 180)"#;

/// The board's queries, by name. All but `OPTIONAL` must answer or the tab shows the
/// error instead of numbers: a board blanks rather than leave stale values up.
/// fleet-bench's gauges, in one query so `vitals::fetch` can ask for them alone.
pub const BENCH_QUERY: &str =
    r#"{__name__=~"agent_bench_(waiting_hours|kpi|kpi_limit|kpi_past|kpi_subject|vital)"}"#;

/// The exporter's GitHub budget: `Infra::github_gap` reads both.
fn rate_queries() -> [(&'static str, String); 2] {
    [
        // Calls GitHub says the exporter's token has left this hour, its emptiest bucket. The
        // budget is per user, shared with every gh session, so 0 is the usual reason GitHub
        // stops answering (2026-11-03: repos at 0 from 21:25Z, every job unattributed).
        (
            "rate_left",
            "min(github_runner_exporter_rate_remaining)".into(),
        ),
        // When the spent bucket resets (epoch seconds), present only while the exporter backs off.
        (
            "rate_reset",
            "max(github_runner_exporter_rate_reset_timestamp)".into(),
        ),
    ]
}

pub fn instant_queries() -> Vec<(&'static str, String)> {
    let mut q = vec![
        ("cc", r#"{__name__=~"cc:.+",__name__!~"cc:host_instance|cc:host_local_gate|cc:host_core_busy_ratio"}"#.into()),
        ("runners", format!("{W} (github_runner_state)")),
        // The kind of job each busy runner runs (unity, unity-build, light, heavy, forgejo, ...),
        // by `runner`. No row for an idle runner, or for a job whose labels name no kind.
        ("job_kind", "max by (runner, kind) (ci_runner_job)".into()),
        ("waiting", format!("{W} (github_actions_job_waiting)")),
        // The ephemeral pools (ARC scale sets, the KEDA forgejo-runner job) with their labels: no
        // runner of theirs is registered between jobs, so these hold the labels a waiting job asks
        // for (`ci::Pool`).
        ("pools", format!("{W} (ci_runner_pool)")),
        // Workflow runs queued and in progress per repo, counted by the exporter past its job lists:
        // the glance head's runs (`ci::runs`).
        ("runs", format!("{W} (github_actions_runs)")),
        // The jobs running on the Forgejo pool now: the one busy read for its pods, which register
        // no runner (`ci::forgejo_running`).
        ("pool_running", format!("{W} (github_pool_jobs_running)")),
        // The jobs GitHub's own runners run now, by repo: the CI glance's github-hosted line.
        ("hosted", format!("{W} (github_hosted_jobs_running) > 0")),
        // GitHub answering the exporter's runner reads. The per-repo run-list sources are left
        // out: one failed call there leaves every runner row intact, so it is no reason to say
        // runner rows may be missing.
        ("api", r#"min(github_runner_exporter_api_ok{kind="runners"})"#.into()),
        // The exporter's last scrape. 0 or absent means every exporter series went stale, which
        // is a missed scrape, not GitHub down.
        ("exporter_up", r#"max(up{job="github-runner-exporter"})"#.into()),
        ("gates", "cc:host_local_gate".into()),
        // Each core's busy share, keyed by host and cpu, so it stays out of `cc` (keyed by host).
        ("cores", "cc:host_core_busy_ratio".into()),
        // Each host's emptiest real filesystem, free share: the NodeDisk* alerts' recording
        // rule, keyed by host through cc:host_instance. A CI host with no row here (the AWS
        // hosts, never scraped) has no disk reading at all, and the machines table says so.
        ("disk", "min by (host) (device:node_filesystem_avail:ratio * on (instance) group_left (host) cc:host_instance)".into()),
        // What a workflow's job usually takes: the exporter's median and p90 over a day of finished
        // jobs, for the CI runners table's USUAL column.
        ("job_usual", r#"github_job_duration_seconds{forge!="forgejo"}"#.into()),
        // Done today's hours, and the local Unity gate failures (Runners' Local Unity table). An absent
        // metric is an empty answer, so the tab says "no data" until the exporters publish them.
        ("hourly", format!("sum by (hour, conclusion, scope) ({W} (github_runs_by_hour))")),
        ("local_hourly", format!("sum by (hour, result) (fleet_local_gate_by_hour {LOCAL_FRESH})")),
        // What is red right now, one row per item: the home-config `cc:red_now` recording rule,
        // which the dashboard's "What is red" table and the waybar day chip also read.
        ("red", "cc:red_now".into()),
        // fleet-bench's window and KPIs, as it judged them, and which of them are the vitals: the
        // phone's agent lines and Home's Vitals.
        ("bench", BENCH_QUERY.into()),
        // Each node's hostname, keyed by host: a runner can name a machine by its hostname
        // (`cachyos-x8664-main`) where node_exporter names it `workstation`; `aliases` joins the two.
        ("uname", "group by (host, nodename) (node_uname_info * on (instance) group_left (host) cc:host_instance)".into()),
        // When each node last booted, for the machines table's UP column.
        ("boot", "max by (host) (node_boot_time_seconds * on (instance) group_left (host) cc:host_instance)".into()),
        // A firing owner runaway by host, class and owner (Space's runaway cell); none is no runaway.
        ("runaway", r#"ALERTS{alertname="HostOwnerRunaway",alertstate="firing"}"#.into()),
    ];
    q.extend(rate_queries());
    // The CI nodes' pods and resources, as the cluster books them (`jobpods::queries`).
    q.extend(crate::jobpods::queries());
    q
}
pub const OPTIONAL: &[&str] = &[
    "red",
    "bench",
    "exporter_up",
    "rate_left",
    "rate_reset",
    "cores",
    "job_kind",
    "pools",
    "unity_trees",
    "disk",
    "job_pods",
    "job_requests",
    "ci_alloc",
    "ci_other",
    "node_state",
    "job_usual",
    "runs",
    "pool_running",
    "hosted",
    "uname",
    "boot",
    "runaway",
];

/// One headline tile of the Infra board: the same on the hub's number line and agent-web's tiles.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Kpi {
    pub name: &'static str,
    pub value: Shown,
    /// The line under the value.
    pub detail: Shown,
    /// The detail with the rollup that gave the hue, the tile's second line on the web.
    pub sub: Shown,
    /// The rollup's verdict on its domain; none for a count that gives no verdict (no tone: blue).
    #[serde(flatten, serialize_with = "crate::home::toned")]
    pub level: Option<Level>,
    /// Where the web tile links, when it does (a hub-relative hash).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub href: Option<&'static str>,
}

impl Kpi {
    /// A tile: its sub is the detail with the rollup that gave the hue, each when it says something.
    fn tile(
        name: &'static str,
        value: String,
        detail: String,
        rollup: String,
        level: Option<Level>,
    ) -> Self {
        let sub = [detail.as_str(), rollup.as_str()]
            .into_iter()
            .filter(|x| !x.is_empty());
        Kpi {
            name,
            value: Shown::note(&value),
            sub: Shown::sub(&sub.collect::<Vec<_>>().join("; ")),
            detail: Shown::note(&detail),
            level,
            href: None,
        }
    }

    fn linked(mut self, href: &'static str) -> Self {
        self.href = Some(href);
        self
    }
}

#[derive(Serialize, Default, Clone, Debug)]
pub struct Infra {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<Shown>,
    /// When Prometheus was asked, unix seconds.
    pub at: u64,
    /// Grafana's base URL, for the boards' links: `CC_GRAFANA_URL` is a dashboard link (the
    /// waybar chip opens it as is), so everything from `/d/` on is dropped here, once.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grafana: Option<String>,
    pub instant: BTreeMap<&'static str, Vec<Series>>,
    /// The `OPTIONAL` queries that failed, each with its error, so a reader whose rows rest on
    /// one can say so instead of drawing what is left (`pods_unread`).
    #[serde(skip)]
    pub unread: Vec<(&'static str, String)>,
    /// `runners_down()` as `gather` found it, for the browser, which only draws it.
    pub down: Vec<Series>,
    /// The CI runners board, built once here for both surfaces (`ci::build`).
    pub ci: Ci,
    /// Every machine and pool, built once here for both surfaces (`machines::build`). agent-web
    /// sends them as their tables' rows, so the board's JSON leaves them out.
    #[serde(skip)]
    pub machines: Vec<Machine>,
    #[serde(skip)]
    pub pools: Vec<Pool>,
    /// The CI job pods (`jobpods::read`), read first so a runner row can name its pod's node.
    #[serde(skip)]
    pub pods: Vec<JobPod>,
    /// Where the cluster's cores and memory go, built once here (`workload::build`).
    pub space: Space,
    /// The headline tiles, judged once here (`kpis`) so both surfaces draw the same numbers
    /// and hues.
    pub kpis: Vec<Kpi>,
    /// The session count, every host (`session_table::count` over fleet-sessions' state.json), read
    /// beside the answers and not from Prometheus; none when the document cannot be read. The
    /// SESSIONS tile reads it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sessions: Option<crate::session_table::Count>,
    /// What Alertmanager says is firing, asked beside the queries so it is cached with them;
    /// none when it was not asked. Only the Alerts join reads it, so the Infra tab's JSON
    /// leaves it out.
    #[serde(skip)]
    pub alertmanager: Option<Result<Vec<Firing>, String>>,
}

/// Grafana's base URL from `CC_GRAFANA_URL`, for any board's dashboard link.
pub fn grafana() -> Option<String> {
    prom::config("CC_GRAFANA_URL").map(|g| grafana_base(&g))
}

fn grafana_base(url: &str) -> String {
    url.split("/d/")
        .next()
        .unwrap_or(url)
        .trim_end_matches('/')
        .to_string()
}

/// Ask every query at once (each is a curl with its own timeout) and keep what answered.
/// Any required query failing, or no `cc:overall_status`, makes the whole answer an error.
pub fn gather() -> Infra {
    // Alertmanager is asked beside Prometheus, and even when Prometheus cannot be, since the
    // Alerts tab shows each source's answer on its own.
    let (am, mut out) = std::thread::scope(|s| {
        let am = s.spawn(alertmanager::read);
        let out = prometheus();
        (am.join().unwrap_or_else(|_| Err("panicked".into())), out)
    });
    out.alertmanager = Some(am);
    // The local gates never reach Prometheus or GitHub: the jobs ledger is their one home.
    out.ci.local = Some(crate::jobs::unity_failed_line(
        &crate::jobs::Paths::from_env(),
        crate::jobs::now(),
    ));
    out
}

fn prometheus() -> Infra {
    let now = crate::jobs::now();
    let mut out = Infra {
        at: now.max(0) as u64,
        grafana: grafana(),
        // Read before `derive` below, which judges the SESSIONS tile from it.
        sessions: crate::session_table::read_count(&crate::boards::fleet_state(), now),
        ..Default::default()
    };
    let base = match prom::base() {
        Ok(b) => b,
        Err(e) => {
            out.error = Some(Shown::note(&e));
            return out;
        }
    };
    let answers: Vec<_> = std::thread::scope(|s| {
        let handles: Vec<_> = instant_queries()
            .into_iter()
            .map(|(name, q)| {
                let base = &base;
                (name, s.spawn(move || prom::instant(base, &q)))
            })
            .collect();
        handles
            .into_iter()
            .map(|(name, h)| (name, h.join().unwrap_or_else(|_| Err("panicked".into()))))
            .collect()
    });
    let mut errors = vec![];
    for (name, res) in answers {
        match res {
            Ok(s) => _ = out.instant.insert(name, s),
            Err(e) if !OPTIONAL.contains(&name) => errors.push(e),
            Err(e) => out.unread.push((name, e)),
        }
    }
    judge(&mut out, errors);
    out.derive();
    out
}

/// A machine's one name: `host` as `Infra::aliases` maps it, else as it is.
pub fn host(alias: &HashMap<String, String>, host: &str) -> String {
    alias.get(host).cloned().unwrap_or_else(|| host.to_string())
}

/// Set `ok` and `error` from the failed required queries, and fail an answer with no
/// `cc:overall_status`: rules not loaded is not an empty green board.
pub fn judge(out: &mut Infra, mut errors: Vec<String>) {
    errors.sort();
    errors.dedup();
    if errors.is_empty()
        && !out
            .instant
            .get("cc")
            .is_some_and(|s| s.iter().any(|x| x.label("__name__") == "cc:overall_status"))
    {
        errors.push("no cc:* series (recording rules not loaded?)".into());
    }
    out.ok = errors.is_empty();
    out.error = (!errors.is_empty()).then(|| Shown::note(&errors.join("; ")));
}

/// A GitHub read the CI rows rest on that failed (`Infra::github_gap`).
enum Gap {
    Scrape,
    Rate,
    Api,
}

impl Infra {
    /// The link to Grafana board `uid`, or None when no Grafana is set (`CC_GRAFANA_URL`).
    pub fn board(&self, uid: &str) -> Option<String> {
        let g = self.grafana.as_deref()?;
        Some(format!("{}/d/{uid}", g.trim_end_matches('/')))
    }

    /// Build what both surfaces draw from the answers, in order: the job pods, the runners down, the CI
    /// board, the machines and pools, the space over both (it counts the pools' jobs done and each
    /// machine's split), then the glance over them.
    pub fn derive(&mut self) {
        self.pods = jobpods::read(self);
        self.down = self.runners_down().into_iter().cloned().collect();
        // The jobs ledger's count is read beside the answers, not built from them: keep it.
        let local = self.ci.local.take();
        self.ci = ci::build(self);
        self.ci.local = local;
        (self.machines, self.pools) = machines::build(self);
        self.space = workload::build(self, &self.machines);
        for m in &mut self.machines {
            m.split = self.space.host(&m.host).map_or_else(Vec::new, |h| {
                crate::display::Shown::notes(h.classes.iter().map(|u| u.line()))
            });
        }
        self.ci.glance = ci::glance(self);
        self.kpis = self.kpis();
    }

    /// GitHub-hosted jobs running now (`cc:github_hosted_running`), 0 when the rule is absent.
    pub fn github_hosted(&self) -> f64 {
        self.cc_values()
            .get("cc:github_hosted_running")
            .copied()
            .unwrap_or(0.0)
    }

    /// The Infra board's headline tiles. A tile's hue is the rollup's verdict on its domain
    /// (`cc:domain_status`, the max of the domain's components and watches that
    /// `cc:overall_status` is the max of), so a tile never reads red under an OK overall or green
    /// under a RED one (ar-5013); the text keeps the count. A component alone would not do:
    /// k3s/nodes, ci/pools and agents/runners stop at 1, and the red comes from the domain's
    /// watches row. WATCHES spans domains, so its hue is the worst of the rollup's watches rows
    /// (`cc:component_status{component="watches"}`). No series is no data, never a guess.
    /// Sessions is a count with no verdict: working of total from `sessions`, the one count of
    /// state.json both surfaces read; `?/?` when the document cannot be read.
    /// The error as a person reads it, when Prometheus did not answer.
    pub fn error_text(&self) -> Option<&str> {
        self.error.as_ref().map(Shown::full)
    }

    pub fn kpis(&self) -> Vec<Kpi> {
        let v = self.cc_values();
        let one = |n: &str| v.get(n).copied();
        let count = |n: &str| one(n).map_or("?".to_string(), |x| format!("{x:.0}"));
        let word = Level::word;
        let (sessions_value, sessions_detail) =
            crate::session_table::tile_text(self.sessions.as_ref());
        let domain = |d: &str| Level::of(one(&format!("cc:domain_status/{d}")));
        let tile = Kpi::tile;
        let roll = |d: &str| {
            let l = domain(d);
            (Some(l), format!("{d} rollup {}", word(l)))
        };
        let g = &self.ci.glance;
        let hosted = self.github_hosted();
        let queue = format!("{} queued, {} runners up", g.queued, g.up_line());
        let (nodes_l, nodes_r) = roll("k3s");
        let (beats_l, beats_r) = roll("machines");
        let (ci_l, ci_r) = roll("ci");
        let (run_l, run_r) = roll("agents");
        let watches = self
            .get("cc")
            .iter()
            .filter(|s| {
                s.label("__name__") == "cc:component_status" && s.label("component") == "watches"
            })
            .filter_map(|s| s.value)
            .fold(None, |m: Option<f64>, x| Some(m.map_or(x, |m| m.max(x))));
        let watch_l = Level::of(watches);
        vec![
            tile(
                "NODES",
                format!(
                    "{}/{}",
                    count("cc:k3s_nodes_ready"),
                    count("cc:k3s_nodes_total")
                ),
                String::new(),
                nodes_r,
                nodes_l,
            ),
            tile(
                "HEARTBEATS",
                format!("{}/{}", count("cc:machines_up"), count("cc:machines_total")),
                String::new(),
                beats_r,
                beats_l,
            ),
            tile(
                "CI RUNNING",
                g.busy.to_string(),
                if hosted > 0.0 {
                    format!("{queue}, +{hosted:.0} github-hosted")
                } else {
                    queue
                },
                ci_r,
                ci_l,
            ),
            tile(
                "AGENT RUNNERS",
                format!("{} failed", count("cc:runners_failed")),
                format!("of {}", count("cc:runners_total")),
                run_r,
                run_l,
            ),
            tile(
                "WATCHES",
                format!("{} tripped", count("cc:watches_tripped")),
                format!(
                    "of {}, {} stale",
                    count("cc:watches_total"),
                    one("cc:watches_stale").unwrap_or(0.0)
                ),
                format!("watches rollup {}", word(watch_l)),
                Some(watch_l),
            )
            .linked("#alerts/watches"),
            tile(
                "SESSIONS",
                sessions_value,
                sessions_detail,
                String::new(),
                None,
            ),
        ]
    }

    /// Hostname -> node name, for a machine whose runner series carry its
    /// hostname while node_exporter's `host` is another name (this workstation is
    /// `cachyos-x8664-main` to its runner and `workstation` to Prometheus). Only a hostname one
    /// node alone has: several Pis are all `raspberrypi`, and none of them is the other.
    pub fn aliases(&self) -> HashMap<String, String> {
        let mut by: HashMap<&str, Vec<&str>> = HashMap::new();
        for s in self.get("uname") {
            let (host, name) = (s.label("host"), s.label("nodename"));
            if !host.is_empty() && !name.is_empty() && host != name {
                by.entry(name).or_default().push(host);
            }
        }
        let hosts: std::collections::HashSet<&str> =
            self.get("uname").iter().map(|s| s.label("host")).collect();
        by.into_iter()
            .filter(|(name, h)| h.len() == 1 && !hosts.contains(name))
            .map(|(name, h)| (name.to_string(), h[0].to_string()))
            .collect()
    }

    /// A runner's machine: the node of the job pod it runs in (an ARC runner is its pod, and
    /// the exporter names only its scale set's owner, `arc-org`), else its `host` label.
    pub fn runner_host(&self, alias: &HashMap<String, String>, s: &Series) -> String {
        match self.pod(s.label("name")) {
            Some(p) if !p.node.is_empty() => p.node.clone(),
            _ => host(alias, s.label("host")),
        }
    }

    /// The job pod by this name, if a runner is one.
    pub fn pod(&self, name: &str) -> Option<&JobPod> {
        self.pods.iter().find(|p| p.pod == name)
    }

    /// One query's series, or none.
    pub fn get(&self, name: &str) -> &[Series] {
        self.instant.get(name).map(Vec::as_slice).unwrap_or(&[])
    }

    /// The kind of job each busy runner runs, by name (`job_kind`): what a busy slot says it
    /// runs, and the pool whose usual job time it is judged by. A runner with two kinds at once
    /// has none, so no hash order picks one.
    pub fn job_kinds(&self) -> HashMap<&str, &str> {
        let mut by: HashMap<&str, Option<&str>> = HashMap::new();
        for s in self
            .get("job_kind")
            .iter()
            .filter(|s| !s.label("kind").is_empty())
        {
            let k = s.label("kind");
            by.entry(s.label("runner"))
                .and_modify(|e| *e = e.filter(|x| *x == k))
                .or_insert(Some(k));
        }
        by.into_iter().filter_map(|(r, k)| Some((r, k?))).collect()
    }

    /// The runners whose liveness CI judges. A Forgejo registration is an ephemeral KEDA
    /// forgejo-runner job pod, offline between jobs by design, and an ARC runner pod (the
    /// exporter's host_of names its host unknown, arc or arc-<set>) reads offline as it goes away;
    /// an ARC pod counts while it is up and drops out of the roster when it is not, as
    /// runner-host-dark's EPHEMERAL_HOSTS. `runners_down` and `runners_up` both read this, so up
    /// plus down is the roster.
    fn judged(&self) -> Vec<&Series> {
        self.get("runners")
            .iter()
            .filter(|s| s.label("forge") != "forgejo")
            .filter(|s| is_up(s) || !ephemeral_host(s.label("host")))
            .collect()
    }

    /// The runners that are down: the judged ones offline or missing whose name no other series
    /// reports up, each name once (two exporter pods report one runner twice during a rollout,
    /// one of them stale). RED NOW on every surface and the phone's CI line read this, so none of
    /// them judges a runner itself. By host, then name.
    pub fn runners_down(&self) -> Vec<&Series> {
        let judged = self.judged();
        let up: std::collections::HashSet<&str> = judged
            .iter()
            .filter(|s| is_up(s))
            .map(|s| s.label("name"))
            .filter(|n| !n.is_empty())
            .collect();
        let mut down: Vec<&Series> = judged
            .into_iter()
            .filter(|s| matches!(s.label("state"), "offline" | "missing"))
            .filter(|s| !up.contains(s.label("name")))
            .collect();
        down.sort_by_key(|s| (s.label("host"), s.label("name")));
        let mut seen = std::collections::HashSet::new();
        down.retain(|s| s.label("name").is_empty() || seen.insert(s.label("name")));
        down
    }

    /// How many judged runners are up (running or idle), each name once by the same rule as
    /// `runners_down`, so up plus down is the roster. A series with no name label is one runner.
    pub fn runners_up(&self) -> u32 {
        let up: Vec<&Series> = self.judged().into_iter().filter(|s| is_up(s)).collect();
        let unnamed = up.iter().filter(|s| s.label("name").is_empty()).count();
        let named: std::collections::HashSet<&str> = up
            .iter()
            .map(|s| s.label("name"))
            .filter(|n| !n.is_empty())
            .collect();
        (named.len() + unnamed) as u32
    }

    /// Why GitHub's runner reads are short, worst first: a missed exporter scrape, GitHub's rate
    /// limit spent, or GitHub not answering the exporter.
    fn github_gap(&self) -> Option<Gap> {
        let one = |q: &str| self.get(q).first().and_then(|s| s.value);
        if one("exporter_up") != Some(1.0) {
            Some(Gap::Scrape)
        } else if one("rate_left") == Some(0.0) {
            Some(Gap::Rate)
        } else if one("api") != Some(1.0) {
            Some(Gap::Api)
        } else {
            None
        }
    }

    /// ` until 16:35` in the reader's local time, from the exporter's reset stamp; empty with
    /// none or one already past. Only `unread` says it: the bar runs on the human's machine, and
    /// a feed line that changed with the stamp would read as a new alert.
    fn until(&self) -> String {
        let t = self.get("rate_reset").first().and_then(|s| s.value);
        t.filter(|t| *t > chrono::Utc::now().timestamp() as f64)
            .and_then(|t| chrono::DateTime::from_timestamp(t as i64, 0))
            .map(|d| format!(" until {}", d.with_timezone(&chrono::Local).format("%H:%M")))
            .unwrap_or_default()
    }

    /// Why the runner rows may be short (`github_gap`). Every CI surface says this one line.
    pub fn feed(&self) -> Option<String> {
        Some(match self.github_gap()? {
            Gap::Scrape => {
                "runner exporter missed its last scrape: runner rows may be missing".into()
            }
            Gap::Rate => {
                "GitHub rate limit spent: runner jobs and history unread until it resets".into()
            }
            Gap::Api => "GitHub not answering the exporter: runner rows may be missing".into(),
        })
    }

    /// `github_gap` in the few words a one-line surface (the waybar) prints in place of its job
    /// counts, which rest on GitHub's reads: never a 0 for a read that failed (2026-12-09).
    pub fn unread(&self) -> Option<String> {
        Some(match self.github_gap()? {
            Gap::Scrape => "feed stale".into(),
            Gap::Rate => format!("GitHub rate-limited{}", self.until()),
            Gap::Api => "GitHub down".into(),
        })
    }

    /// Why the CI job pods are unread, when `job_pods` or `job_requests` failed: every machine
    /// row's jobs and taken units rest on them, so the CI surfaces say this line, not the rest.
    pub fn pods_unread(&self) -> Option<String> {
        self.unread
            .iter()
            .find(|(n, _)| ["job_pods", "job_requests"].contains(n))
            .map(|(n, e)| {
                format!("cluster pods unread ({n}: {e}): ARC jobs on one cluster row, taken hidden")
            })
    }

    /// The CI surfaces' one feed line: a failed pod read first, since it makes every machine row
    /// wrong, then `feed`, both when both hold.
    pub fn ci_feed(&self) -> Option<String> {
        let why: Vec<String> = [self.pods_unread(), self.feed()]
            .into_iter()
            .flatten()
            .collect();
        (!why.is_empty()).then(|| why.join("; "))
    }

    /// The `cc` series keyed as the boards key them: `name` or `name/<domain|host|pool|site>`.
    pub fn cc_values(&self) -> HashMap<String, f64> {
        let mut v = HashMap::new();
        for s in self.get("cc") {
            let name = s.label("__name__");
            let sub = if name == "cc:domain_status" {
                s.label("domain")
            } else {
                ["host", "pool", "site"]
                    .into_iter()
                    .map(|k| s.label(k))
                    .find(|x| !x.is_empty())
                    .unwrap_or("")
            };
            let key = if sub.is_empty() {
                name.to_string()
            } else {
                format!("{name}/{sub}")
            };
            if let Some(x) = s.value {
                v.insert(key, x);
            }
        }
        v
    }

    /// The health chips (`cc:domain_status`) in strip order, for Home's HEALTH line, Infra's
    /// health section and the Domains figures; the ALWAYS domains show even with no status, as
    /// no data, and a domain DOMAINS does not name (a new rule's, printer's) follows by name, so
    /// every domain Prometheus has is a chip.
    pub fn health(&self) -> Vec<Chip> {
        let v = self.cc_values();
        let chip = |d: &str, s: Option<f64>| Chip {
            domain: d.into(),
            level: Level::of(s),
        };
        let known = DOMAINS.iter().filter_map(|d| {
            let s = v.get(&format!("cc:domain_status/{d}")).copied();
            (s.is_some() || ALWAYS.contains(d)).then(|| chip(d, s))
        });
        let mut new: Vec<(&str, f64)> = v
            .iter()
            .filter_map(|(k, x)| Some((k.strip_prefix("cc:domain_status/")?, *x)))
            .filter(|(d, _)| !DOMAINS.contains(d))
            .collect();
        new.sort_by(|a, b| a.0.cmp(b.0));
        known
            .chain(new.into_iter().map(|(d, x)| chip(d, Some(x))))
            .collect()
    }

    /// The domains down, warn and up (`cc:domain_status` 2, 1, 0), the System figures; an
    /// ALWAYS domain with no status is none of them.
    pub fn domains(&self) -> (usize, usize, usize) {
        let h = self.health();
        let n = |l: Level| h.iter().filter(|c| c.level == l).count();
        (n(Level::Red), n(Level::Warn), n(Level::Ok))
    }
}

/// A runner series that can take a job now.
fn is_up(s: &Series) -> bool {
    matches!(s.label("state"), "running" | "idle")
}

/// A host the exporter gives an ARC runner pod: unknown, arc or arc-<set>.
pub fn ephemeral_host(host: &str) -> bool {
    host == "unknown" || host == "arc" || host.starts_with("arc-")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cc(name: &str, label: (&str, &str), v: f64) -> Series {
        let mut labels = std::collections::BTreeMap::new();
        labels.insert("__name__".to_string(), name.to_string());
        labels.insert(label.0.to_string(), label.1.to_string());
        Series {
            labels,
            value: Some(v),
            points: vec![],
        }
    }

    #[test]
    fn a_tile_takes_its_hue_from_its_domain_rollup_and_sessions_read_one_series() {
        let mut i = Infra::default();
        let mut watches = cc("cc:component_status", ("component", "watches"), 2.0);
        watches.labels.insert("domain".into(), "ci".into());
        i.instant.insert(
            "cc",
            vec![
                cc("cc:domain_status", ("domain", "k3s"), 0.0),
                cc("cc:domain_status", ("domain", "ci"), 1.0),
                watches,
                // The Prometheus session series feed no tile: the count is state.json's.
                cc("cc:sessions_working", ("x", "y"), 7.0),
                cc("cc:sessions_total", ("x", "y"), 70.0),
            ],
        );
        i.sessions = Some(crate::session_table::count(&serde_json::json!({
            "sessions": [
                {"bucket": "WORKING"}, {"bucket": "WORKING"}, {"bucket": "WORKING"},
                {"bucket": "NEEDS", "host": "mini"}, {"bucket": "DONE"},
            ],
            "silent": [{"host": "asus", "why": "did not answer"}],
        })));
        let k = i.kpis();
        let by = |n: &str| k.iter().find(|t| t.name == n).unwrap();
        assert_eq!(by("NODES").level, Some(Level::Ok));
        assert_eq!(by("NODES").value, "?/?");
        assert_eq!(by("NODES").sub, "k3s rollup OK");
        // No machines domain series: no data, never green.
        assert_eq!(by("HEARTBEATS").level, Some(Level::Nodata));
        assert_eq!(by("CI RUNNING").level, Some(Level::Warn));
        assert_eq!(by("WATCHES").level, Some(Level::Red));
        assert_eq!(by("WATCHES").href, Some("#alerts/watches"));
        assert_eq!(by("NODES").href, None);
        assert!(by("WATCHES").sub.full().ends_with("watches rollup RED"));
        // Sessions give a count and no verdict, from state.json, and name a host it could not read.
        assert_eq!(by("SESSIONS").value, "3/5");
        assert_eq!(by("SESSIONS").level, None);
        assert_eq!(by("SESSIONS").detail, "working, 1 need you, asus not read");
        i.sessions = None;
        assert_eq!(
            i.kpis()
                .iter()
                .find(|t| t.name == "SESSIONS")
                .unwrap()
                .value,
            "?/?"
        );
    }

    #[test]
    fn health_keeps_strip_order_and_always_shows_k3s_ci_and_projects() {
        let mut i = Infra::default();
        i.instant.insert(
            "cc",
            vec![
                cc("cc:domain_status", ("domain", "prod"), 1.0),
                cc("cc:domain_status", ("domain", "ci"), 2.0),
                cc("cc:pool_status", ("pool", "unity"), 1.0),
                cc("cc:domain_status", ("domain", "printer"), 0.0),
            ],
        );
        let h = i.health();
        let names: Vec<_> = h.iter().map(|c| c.domain.as_str()).collect();
        // printer is no DOMAINS entry: it follows the strip rather than going missing.
        assert_eq!(names, ["k3s", "ci", "projects", "prod", "printer"]);
        assert_eq!(h[4].level, Level::Ok);
        assert_eq!(
            i.domains(),
            (1, 1, 1),
            "no data is neither down, warn nor up"
        );
        assert_eq!(h[0].level, Level::Nodata);
        assert_eq!(h[1].level, Level::Red);
        assert_eq!(h[2].level, Level::Nodata);
        assert_eq!(h[3].level, Level::Warn);
        assert_eq!(i.cc_values().get("cc:pool_status/unity"), Some(&1.0));
    }

    fn runner(name: &str, host: &str, state: &str) -> Series {
        let mut s = cc("github_runner_state", ("name", name), 0.0);
        s.labels.insert("host".into(), host.into());
        s.labels.insert("state".into(), state.into());
        s
    }

    #[test]
    fn an_offline_runner_is_down_and_a_forgejo_or_arc_registration_is_not_judged() {
        let mut i = Infra::default();
        let mut seat = runner("ms-a2-forgejo-1", "ms-a2", "offline");
        seat.labels.insert("forge".into(), "forgejo".into());
        i.instant.insert(
            "runners",
            vec![
                seat,
                runner("ms-a2-light-1", "ms-a2", "offline"),
                runner("old-box-1", "old-box", "missing"),
                runner("razer-1", "razer-laptop", "idle"),
                runner("arc-org-light-x7k2p-runner-q9z4m", "arc-org", "offline"),
                runner("arc-repo-dotfiles-runner-xzsf2", "unknown", "offline"),
            ],
        );
        let names: Vec<String> = i
            .runners_down()
            .iter()
            .map(|s| s.label("name").to_string())
            .collect();
        assert_eq!(names, ["ms-a2-light-1", "old-box-1"]);
        assert_eq!(i.runners_up(), 1);
    }

    #[test]
    fn the_feed_line_names_the_likeliest_cause_first() {
        let mut i = Infra::default();
        let one = |n: &str, v: f64| vec![cc(n, ("job", "x"), v)];
        assert_eq!(
            i.feed().as_deref(),
            Some("runner exporter missed its last scrape: runner rows may be missing")
        );
        assert_eq!(i.unread().as_deref(), Some("feed stale"));
        i.instant.insert("exporter_up", one("up", 1.0));
        i.instant.insert("rate_left", one("rate", 0.0));
        assert!(i.feed().unwrap().starts_with("GitHub rate limit spent: "));
        assert_eq!(i.unread().as_deref(), Some("GitHub rate-limited"));
        // A reset already past says no time; one ahead says when.
        i.instant
            .insert("rate_reset", one("reset", 1_765_240_539.0));
        assert_eq!(i.unread().as_deref(), Some("GitHub rate-limited"));
        let soon = chrono::Utc::now().timestamp() as f64 + 600.0;
        i.instant.insert("rate_reset", one("reset", soon));
        assert!(i
            .unread()
            .unwrap()
            .starts_with("GitHub rate-limited until "));
        assert!(i.feed().unwrap().starts_with("GitHub rate limit spent: "));
        i.instant.insert("rate_left", one("rate", 40.0));
        i.instant.insert("api", one("api", 1.0));
        assert_eq!(i.feed(), None);
        assert_eq!(i.unread(), None);
    }

    #[test]
    fn the_grafana_link_is_cut_to_its_base() {
        assert_eq!(
            grafana_base("https://g.lan/d/kb-ci-runners"),
            "https://g.lan"
        );
        assert_eq!(grafana_base("https://g.lan/"), "https://g.lan");
    }

    #[test]
    fn only_the_extras_are_optional() {
        let names: Vec<_> = instant_queries().into_iter().map(|(n, _)| n).collect();
        assert!(OPTIONAL.iter().all(|o| names.contains(o)));
        assert_eq!(
            OPTIONAL,
            [
                "red",
                "bench",
                "exporter_up",
                "rate_left",
                "rate_reset",
                "cores",
                "job_kind",
                "pools",
                "unity_trees",
                "disk",
                "job_pods",
                "job_requests",
                "ci_alloc",
                "ci_other",
                "node_state",
                "job_usual",
                "runs",
                "pool_running",
                "hosted",
                "uname",
                "boot",
                "runaway"
            ]
        );
    }

    /// A tile with a verdict sends its tone; a count with none sends a null level and no tone.
    #[test]
    fn a_kpi_sends_a_tone_only_with_a_verdict() {
        let kpi = |level| Kpi {
            name: "CI",
            value: Shown::note("5"),
            detail: Shown::default(),
            sub: Shown::default(),
            level,
            href: None,
        };
        let red = serde_json::to_value(kpi(Some(Level::Red))).unwrap();
        assert_eq!(
            (red["level"].as_str(), red["tone"].as_str()),
            (Some("red"), Some("bad"))
        );
        let none = serde_json::to_value(kpi(None)).unwrap();
        assert!(none["level"].is_null());
        assert!(none.get("tone").is_none());
    }
}
