//! A machine's page lists described once (`view`): its sensors, slots and CI jobs running, what
//! runs on it now (pods, containers, processes, agent sessions, services), its downtime, the CI
//! jobs that ran there and the alerts that name it, in the page's order. A word, a column or a
//! tone of these lists is written here; hub-tui's `pagedraw.rs` and agent-web's `page.js` only draw
//! it, each with its own 7-day chart before `down`. A part a reader could not read, or a collector
//! that is not installed, is a head that says so, never an empty list.

use std::collections::HashMap;

use agent_core::fmt::dur_secs;

use super::{head, link};
use crate::alerts::Alert;
use crate::ci::Slot;
use crate::display::Shown;
use crate::host_history::Down;
use crate::host_now::{bytes, Device, HostNow, Pod, Proc, Session, HOT_C};
use crate::machine_page::{MachinePage, RecentJob, SlotUse};
use crate::reading::NOT_READ;
use crate::table::{self, Keys, Row as _, Summary, View};
use crate::view::{clock, Cell, Col, Head, Part, Row, Run, Section, Table, Tone};

/// Writes `MACHINE_TABLES` and each list's element id (`infra-<prefix>`) from one roster.
macro_rules! lists {
    ($(($name:literal, $pre:literal)),* $(,)?) => {
        /// The page's lists and the prefix of each one's view keys in the URL, beside the tab's
        /// own (`super::TABLES`): agent-web reads its keys under these and infra.js
        /// `MACHINE_TABLES` is written from them (assets.rs `generated`).
        pub const MACHINE_TABLES: [(&str, &str); 10] = [$(($name, $pre)),*];
        /// Each list's element id, in `MACHINE_TABLES` order: the web's bar routes its events by it.
        const IDS: [&str; 10] = [$(concat!("infra-", $pre)),*];
    };
}

lists![
    ("devices", "hd"),
    ("slots", "hs"),
    ("running", "hr"),
    ("pods", "hp"),
    ("containers", "hc"),
    ("processes", "hx"),
    ("sessions", "ha"),
    ("down", "hw"),
    ("recent", "hj"),
    ("alerts", "hl"),
];

/// The view each list is drawn under, in `MACHINE_TABLES` order, and the page of rows each one
/// keeps: none for the terminal, which draws every list whole to its fold.
#[derive(Debug, Default, Clone)]
pub struct MachineOpts {
    pub views: [View; 10],
    pub pages: Option<[usize; 10]>,
}

impl MachineOpts {
    /// Each list's view and page from a request's query, under its `MACHINE_TABLES` keys.
    pub fn of(q: &HashMap<String, String>) -> Self {
        let k = |i: usize| Keys::of(q, MACHINE_TABLES[i].1);
        Self {
            views: [
                k(0).view::<Device>(),
                k(1).view::<SlotUse>(),
                k(2).view::<Slot>(),
                k(3).view::<Pod>(),
                k(4).view::<Proc>(),
                k(5).view::<Proc>(),
                k(6).view::<Session>(),
                k(7).view::<Down>(),
                k(8).view::<RecentJob>(),
                k(9).view::<Alert>(),
            ],
            pages: Some(std::array::from_fn(|i| k(i).page())),
        }
    }
}

/// List `name`'s place in `MACHINE_TABLES`.
fn at(name: &str) -> usize {
    MACHINE_TABLES
        .iter()
        .position(|(n, _)| *n == name)
        .unwrap_or_default()
}

/// List `name`'s rows under its view, cut to the page its keys ask for when the surface pages.
fn view<'r, R: table::Row>(rows: &'r [R], name: &str, o: &MachineOpts) -> (Vec<&'r R>, Summary) {
    let i = at(name);
    let (mut shown, mut t) = o.views[i].summary(rows);
    if let Some(pages) = &o.pages {
        let per = crate::layout::page_rows(&format!("infra/{name}"));
        table::page(&mut shown, &mut t, pages[i], per);
    }
    (shown, t)
}

/// List `name` as its section: one table under its keys and id.
fn list(name: &'static str, t: Table) -> Section {
    let i = at(name);
    Section {
        id: name,
        head: None,
        parts: vec![Part::table(Table {
            pre: MACHINE_TABLES[i].1,
            id: IDS[i],
            hint: "search",
            ..t
        })],
    }
}

/// A part with no list to show: its head, in `tone`, saying why.
fn said(id: &'static str, name: &str, says: &str, tone: Tone) -> Section {
    Section {
        id,
        head: None,
        parts: vec![Part::table(Table {
            head: Some(Head {
                name: Shown::title(name),
                count: None,
                tone,
                says: Some(Shown::note_kept(says)),
                fold: None,
            }),
            ..Table::default()
        })],
    }
}

/// `not read: <why>` when a reader's query failed.
fn not_read(why: &str) -> String {
    format!("{NOT_READ}: {why}")
}

/// `0.70` cores, or `-`.
fn cores(c: Option<f64>) -> String {
    c.map_or("-".into(), |c| format!("{c:.2}"))
}

fn mem(m: Option<f64>) -> String {
    m.map_or("-".into(), bytes)
}

fn dash(s: &str) -> &str {
    if s.is_empty() {
        "-"
    } else {
        s
    }
}

/// The machine's lists, in the page's order; `now` tells each clock.
pub fn machine_page_of(p: &MachinePage, o: &MachineOpts, now: i64) -> Vec<Section> {
    let mut out = vec![match &p.live {
        Some(l) => sensors(l, o),
        None => said("devices", "Sensors", NOT_READ, Tone::Warn),
    }];
    out.push(slots(&p.slots, &p.slots_head, o));
    out.push(running(&p.running, o));
    if let Some(l) = &p.live {
        out.push(pods(l, o));
        out.extend(inventory(l, o));
    }
    out.push(match &p.history {
        None => said("down", "Downtime", NOT_READ, Tone::Warn),
        Some(h) => match &h.down_unread {
            Some(why) => said("down", "Downtime", &not_read(why.full()), Tone::Warn),
            None => downtime(&h.down, o, now),
        },
    });
    out.push(recent(&p.recent, o, now));
    out.push(alerts(&p.alerts, o, now));
    out
}

/// Every device's temperatures and fans, a hot one amber; the head is amber when any is, over the
/// whole list and not the rows a search or a page leaves.
fn sensors(l: &HostNow, o: &MachineOpts) -> Section {
    if let Some(why) = l.unread.get("sensors") {
        return said("devices", "Sensors", &not_read(why), Tone::Warn);
    }
    let (shown, t) = view(&l.devices, "devices", o);
    let hot = l.devices.iter().any(|d| d.in_state("hot"));
    let says = (!l.devices.is_empty()).then(|| format!("amber at {HOT_C:.0}C"));
    let rows = shown
        .iter()
        .map(|d| {
            Row::of(vec![
                Cell::new(dash(&d.device)),
                Cell::tone(
                    &d.hottest.map_or("-".into(), |c| format!("{c:.0}C")),
                    Tone::warn_if(d.in_state("hot"), Tone::Plain),
                ),
                Cell::new(dash(&d.readings())),
                Cell::tone(dash(&d.driver), Tone::Dim),
            ])
        })
        .collect();
    list(
        "devices",
        Table {
            head: head(
                "Sensors",
                &t,
                Tone::warn_if(hot, Tone::Plain),
                says.as_deref(),
            ),
            cols: vec![
                Col::new("device", "device", false, 0),
                Col::new("hottest", "hottest", true, 1),
                Col::new("readings", "readings", false, 2).flex(16),
                Col::new("chip", "chip", false, 3),
            ],
            rows,
            empty: Some(Shown::note_kept(
                "Its node exporter publishes no hwmon reading.",
            )),
            view: Some(t),
            ..Table::default()
        },
    )
}

/// Each fixed runner and what it does, the job pods by kind with what they request, then the rest
/// of the machine by class; a class row has no `now` and no job. A fixed runner requests nothing,
/// so its cores and memory stay empty (`SlotUse::cores_text`).
fn slots(rows: &[SlotUse], says: &Shown, o: &MachineOpts) -> Section {
    let (shown, t) = view(rows, "slots", o);
    let rows = shown
        .iter()
        .map(|s| {
            let class = s.state.is_empty();
            Row::of(vec![
                Cell::tone(&s.slot, if class { Tone::Dim } else { Tone::Plain }),
                Cell::tone(&s.state, Tone::warn_if(s.state == "off", Tone::Plain)),
                Cell::new(if class { "" } else { dash(&s.job) }),
                Cell::new(&s.cores_text()),
                Cell::new(&s.mem_text()),
            ])
        })
        .collect();
    list(
        "slots",
        Table {
            head: head("Slots", &t, Tone::Plain, Some(says.full())),
            cols: vec![
                Col::new("slot", "slot", false, 1),
                Col::new("now", "now", false, 2).pill(),
                Col::new("job", "job", false, 0).flex(10),
                Col::new("cores", "cores", true, 3),
                Col::new("mem", "mem", true, 4),
            ],
            rows,
            empty: Some(Shown::note_kept("No runner and no core reading.")),
            view: Some(t),
            ..Table::default()
        },
    )
}

/// Its busy CI slots and local gates, a job past its usual time amber.
fn running(rows: &[Slot], o: &MachineOpts) -> Section {
    let (shown, t) = view(rows, "running", o);
    let rows = shown
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let secs = |v: Option<i64>| v.map_or("-".into(), |r| dur_secs(r as f64));
            Row::of(vec![
                Cell::new(dash(&s.job)),
                Cell {
                    href: link(&t, i, "pool"),
                    ..Cell::tone(dash(&s.pool), Tone::Dim)
                },
                Cell::new(dash(&s.slot)),
                Cell::tone(&secs(s.ran), Tone::warn_if(s.late, Tone::Plain)),
                Cell::tone(&secs(s.usual), Tone::Dim),
                Cell::tone(dash(&s.reference()), Tone::Dim),
            ])
        })
        .collect();
    list(
        "running",
        Table {
            head: head("Running", &t, Tone::Plain, None),
            cols: vec![
                Col::new("job", "job", false, 0).flex(12),
                Col::new("pool", "pool", false, 1),
                Col::new("slot", "slot", false, 3),
                Col::new("ran", "ran", true, 2),
                Col::new("usual", "usual", true, 4),
                Col::new("ref", "ref", false, 5),
            ],
            rows,
            empty: Some(Shown::note_kept("No CI job runs here.")),
            view: Some(t),
            ..Table::default()
        },
    )
}

/// Its Kubernetes pods, busiest first, headed by what they use together.
fn pods(l: &HostNow, o: &MachineOpts) -> Section {
    if let Some(why) = l.unread.get("pods") {
        return said("pods", "Pods", &not_read(why), Tone::Warn);
    }
    let (shown, t) = view(&l.pods, "pods", o);
    let cpu: f64 = l.pods.iter().filter_map(|x| x.cpu).sum();
    let used: f64 = l.pods.iter().filter_map(|x| x.mem).sum();
    let says = (!l.pods.is_empty()).then(|| format!("{cpu:.2} cores, {} together", bytes(used)));
    let rows = shown
        .iter()
        .map(|x| {
            Row::of(vec![
                Cell::new(dash(&x.pod)),
                Cell::tone(dash(&x.namespace), Tone::Dim),
                Cell::new(&cores(x.cpu)),
                Cell::new(&mem(x.mem)),
            ])
        })
        .collect();
    list(
        "pods",
        Table {
            head: head("Pods", &t, Tone::Plain, says.as_deref()),
            cols: vec![
                Col::new("pod", "pod", false, 0).flex(16),
                Col::new("namespace", "namespace", false, 3),
                Col::new("cpu", "cpu cores", true, 1),
                Col::new("mem", "mem", true, 2),
            ],
            rows,
            empty: Some(Shown::note_kept("No Kubernetes pod runs here.")),
            view: Some(t),
            ..Table::default()
        },
    )
}

/// What runs outside Kubernetes: Docker containers, the busiest processes, agent sessions and
/// running services, or one head that says why none is read.
fn inventory(l: &HostNow, o: &MachineOpts) -> Vec<Section> {
    const WHAT: &str = "Containers, processes, agent sessions, services";
    if let Some(why) = l.unread.get("inventory") {
        return vec![said("inventory", WHAT, &not_read(why), Tone::Warn)];
    }
    if !l.inventory {
        let says =
            "not collected: no node_inventory.prom (home-config role node-inventory-metrics)";
        return vec![said("inventory", WHAT, says, Tone::Warn)];
    }
    let total = l
        .processes_total
        .map_or(String::new(), |n| format!(" of {n:.0} processes"));
    vec![
        procs(
            "containers",
            "Containers",
            &l.containers,
            None,
            "No Docker container runs here.",
            o,
        ),
        procs(
            "processes",
            "Processes",
            &l.processes,
            Some(&format!("the busiest names{total}, by cpu and memory")),
            "No process reading.",
            o,
        ),
        sessions(&l.sessions, o),
        services(&l.services),
    ]
}

/// Containers (with their image) or processes (with how many of each name), busiest first.
fn procs(
    name: &'static str,
    title: &str,
    rows: &[Proc],
    says: Option<&str>,
    empty: &str,
    o: &MachineOpts,
) -> Section {
    let image = name == "containers";
    let (shown, t) = view(rows, name, o);
    let rows = shown
        .iter()
        .map(|x| {
            let second = if image {
                Cell::tone(dash(&x.image), Tone::Dim)
            } else {
                Cell::new(&x.count.map_or("-".into(), |n| format!("{n:.0}")))
            };
            Row::of(vec![
                Cell::new(dash(&x.process)),
                second,
                Cell::new(&cores(x.cpu)),
                Cell::new(&mem(x.mem)),
            ])
        })
        .collect();
    let second = if image {
        Col::new("image", "image", false, 3)
    } else {
        Col::new("count", "count", true, 3)
    };
    list(
        name,
        Table {
            head: head(title, &t, Tone::Plain, says),
            cols: vec![
                Col::new("name", "name", false, 0).flex(16),
                second,
                Col::new("cpu", "cpu cores", true, 1),
                Col::new("mem", "mem", true, 2),
            ],
            rows,
            empty: Some(Shown::note_kept(empty)),
            view: Some(t),
            ..Table::default()
        },
    )
}

/// Each agent session in its own scope: project, item, CPU, memory, then its test runs' cores.
fn sessions(rows: &[Session], o: &MachineOpts) -> Section {
    let (shown, t) = view(rows, "sessions", o);
    let says = (!rows.is_empty()).then_some("in their own scopes, the busiest first");
    let rows = shown
        .iter()
        .map(|x| {
            Row::of(vec![
                Cell::new(dash(&x.project)),
                Cell::new(dash(&x.queue_item)),
                Cell::new(&cores(x.cpu)),
                Cell::new(&mem(x.mem)),
                Cell::tone(dash(x.tests.full()), Tone::Dim),
            ])
        })
        .collect();
    list(
        "sessions",
        Table {
            head: head("Agent sessions", &t, Tone::Plain, says),
            cols: vec![
                Col::new("project", "project", false, 0),
                Col::new("item", "item", false, 1),
                Col::new("cpu", "cpu cores", true, 2),
                Col::new("mem", "mem", true, 3),
                Col::new("tests", "tests", false, 4).flex(12),
            ],
            rows,
            empty: Some(Shown::note_kept(
                "No agent session runs in its own scope here.",
            )),
            view: Some(t),
            ..Table::default()
        },
    )
}

/// The systemd services running, their names as one wrapped line.
fn services(names: &[String]) -> Section {
    let mut parts = vec![Part::table(Table {
        head: Some(Head {
            name: Shown::title("Services"),
            count: Some(names.len().to_string()),
            tone: Tone::Plain,
            says: None,
            fold: None,
        }),
        empty: names
            .is_empty()
            .then(|| Shown::note_kept("No systemd service running.")),
        ..Table::default()
    })];
    if !names.is_empty() {
        parts.push(Part::Field {
            label: "running",
            runs: vec![Run::new(&names.join(" "), Tone::Plain)],
        });
    }
    Section {
        id: "services",
        head: None,
        parts,
    }
}

/// Its downtime records, newest first, an unexplained one amber.
fn downtime(rows: &[Down], o: &MachineOpts, now: i64) -> Section {
    let (shown, t) = view(rows, "down", o);
    let rows = shown
        .iter()
        .map(|d| {
            Row::of(vec![
                Cell::new(&clock(d.from as i64, now)),
                Cell::new(&clock(d.to as i64, now)),
                Cell::new(&dur_secs(d.to.saturating_sub(d.from) as f64)),
                Cell::tone(
                    &d.down_cause,
                    Tone::warn_if(d.in_state("unexplained"), Tone::Plain),
                ),
                Cell::tone(d.why.full(), Tone::Dim),
            ])
        })
        .collect();
    list(
        "down",
        Table {
            head: head("Downtime", &t, Tone::Plain, None),
            cols: vec![
                Col::new("from", "from", false, 0),
                Col::new("to", "to", false, 3),
                Col::new("took", "took", true, 2),
                Col::new("cause", "cause", false, 1),
                Col::new("why", "why", false, 4).flex(12),
            ],
            rows,
            empty: Some(Shown::note_kept(
                "No downtime record in the window. One is written once a downtime ends.",
            )),
            view: Some(t),
            ..Table::default()
        },
    )
}

/// The CI jobs that ran there, newest first, a failure red.
fn recent(rows: &[RecentJob], o: &MachineOpts, now: i64) -> Section {
    let (shown, t) = view(rows, "recent", o);
    let rows = shown
        .iter()
        .enumerate()
        .map(|(i, j)| {
            let (word, tone) = match j.result.as_str() {
                "" => ("running", Tone::Dim),
                "success" => ("success", Tone::Ok),
                s @ ("failure" | "timed_out" | "startup_failure" | "action_required") => {
                    (s, Tone::Bad)
                }
                s @ ("cancelled" | "stale") => (s, Tone::Warn),
                s => (s, Tone::Dim),
            };
            Row::of(vec![
                Cell {
                    href: link(&t, i, "started"),
                    ..Cell::new(&j.started.map_or("-".into(), |s| clock(s, now)))
                },
                Cell::tone(dash(&j.repo), Tone::Dim),
                Cell {
                    href: link(&t, i, "job"),
                    ..Cell::new(dash(&j.job))
                },
                Cell::tone(dash(&j.runner), Tone::Dim),
                Cell::tone(word, tone),
                Cell::new(&j.took.map_or("-".into(), |s| dur_secs(s as f64))),
            ])
        })
        .collect();
    list(
        "recent",
        Table {
            head: head("Recent CI jobs", &t, Tone::Plain, None),
            cols: vec![
                Col::new("started", "started", false, 2),
                Col::new("repo", "repo", false, 4),
                Col::new("job", "job", false, 0).flex(12),
                Col::new("runner", "runner", false, 5),
                Col::new("conclusion", "conclusion", false, 1).pill(),
                Col::new("took", "took", true, 3),
            ],
            rows,
            empty: Some(Shown::note_kept("No CI job in the archive ran there.")),
            view: Some(t),
            ..Table::default()
        },
    )
}

/// The firing alerts that name it; the head is amber while any does.
fn alerts(rows: &[Alert], o: &MachineOpts, now: i64) -> Section {
    let (shown, t) = view(rows, "alerts", o);
    let rows_out = shown
        .iter()
        .map(|a| {
            Row::of(vec![
                Cell::tone(dash(&a.sev), Tone::level(a.sev_level)),
                Cell::new(a.what.full()),
                Cell::tone(dash(&a.source), Tone::Dim),
                Cell::new(&a.since.map_or("-".into(), |s| clock(s, now))),
                Cell {
                    href: (!a.owner_href.is_empty()).then(|| a.owner_href.clone()),
                    ..Cell::new(dash(&a.owner))
                },
                Cell::tone(dash(&a.state), Tone::level(a.state_level)),
            ])
        })
        .collect();
    list(
        "alerts",
        Table {
            head: head(
                "Alerts",
                &t,
                Tone::warn_if(!rows.is_empty(), Tone::Plain),
                None,
            ),
            cols: vec![
                Col::new("sev", "sev", false, 2).pill(),
                Col::new("what", "what", false, 0).flex(16),
                Col::new("source", "source", false, 5),
                Col::new("since", "since", false, 3),
                Col::new("owner", "owner", false, 4),
                Col::new("state", "state", false, 1).pill(),
            ],
            rows: rows_out,
            empty: Some(Shown::note_kept("Nothing firing names it.")),
            view: Some(t),
            ..Table::default()
        },
    )
}

#[cfg(test)]
mod tests;
