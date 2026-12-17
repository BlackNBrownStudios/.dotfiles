//! Where each machine's cores, memory and disk go: the Space table of Infra > Machines, one row
//! per machine split by owner class, read once for the hub TUI and agent-web (plans
//! curried-squishing-mountain, now-tah-twe-have-inherited-galaxy). It reads the `cc:host_class_*`,
//! `cc:host_ns_cores` and `cc:host_owner_cores` rules (home-config
//! `apps/monitoring/prometheus-rules-command-center.yaml`) and the firing `HostOwnerRunaway`
//! alerts, so nothing here measures a class or derives one from another: not named `capacity`,
//! which is the Sessions header (`capacity.rs`).
//!
//! The classes are the series' own `class` labels, so a class home-config's owner map adds shows
//! up with no change here. Every class has a measured `used` and, where something reserves, a
//! declared `reserved`. A reading a host lacks is `reading::NO_DATA` or a dash, never 0: a host
//! with no node inventory (Windows, AWS, the routers) has no split, reads `no data` in each class
//! cell and is named under the table, as is one with a split but no owner reading (the mac-mini).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Mutex, OnceLock};

use serde::Serialize;

use crate::display::Shown;
use crate::infra::{self, Infra};
use crate::links::{Kind, Link};
use crate::machine_page::{short, whole, GIB};
use crate::machines::{Machine, DISK_LOW, MEM_HIGH};
use crate::reading::NO_DATA;
use crate::table::{Row, Val};
use crate::vocab::Level;

/// The class of cores no owner rule claims, and the class of what is left: both close the list.
pub const OTHER_CLASS: &str = "other";
pub const FREE: &str = "free";
/// The named classes the Space table gives a column each, the busiest cluster-wide first; any
/// past them fold into the other column, which the notes line names them under. Eight is the
/// owner map's classes with room for one more before the table passes 100 terminal columns.
pub const CLASS_COLUMNS: usize = 8; // mechanism: the table's width, a display limit
/// Other's share of the busy cores at or past which the head shows it amber. Other is the cores
/// no owner claims, so past a tenth of the busy cores a runaway can hide in it unseen (plan
/// now-tah-twe-have-inherited-galaxy; the human sets the target).
pub const OTHER_HIGH: f64 = 0.10; // mechanism: a head tone only; HostOwnerRunaway is the alert
/// The class column keys, `c1` to `c8`, each headed by the class `Space::columns` puts there.
const SLOTS: [&str; CLASS_COLUMNS] = ["c1", "c2", "c3", "c4", "c5", "c6", "c7", "c8"];
/// The namespaces the apps note names, busiest first.
const NAMESPACES: usize = 3;
/// The series that carry a machine's split, each by host and class.
const CLASS_RULES: [&str; 4] = [
    "cc:host_class_cores",
    "cc:host_class_mem_bytes",
    "cc:host_class_reserved_cores",
    "cc:host_class_reserved_mem_bytes",
];

/// A class label as a `&'static str`, leaked once per distinct name. The names are the series'
/// `class` labels, a handful home-config's owner map sets, and the hub TUI's table header takes
/// `&'static str`, as the fixed list these replace did.
pub fn intern(s: &str) -> &'static str {
    static NAMES: OnceLock<Mutex<BTreeSet<&'static str>>> = OnceLock::new();
    let mut set = NAMES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(n) = set.get(s) {
        return n;
    }
    let n: &'static str = Box::leak(s.to_owned().into_boxed_str());
    set.insert(n);
    n
}

/// One class on one machine, or summed over the cluster.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct Use {
    pub class: &'static str,
    /// Cores and memory (bytes) the class uses; for `free` what is left.
    pub cores: Option<f64>,
    pub mem: Option<f64>,
    /// What the class holds back, where something does.
    pub reserved_cores: Option<f64>,
    pub reserved_mem: Option<f64>,
}

impl Use {
    /// Reserved cores not yet used; none where nothing reserves.
    pub fn room(&self) -> Option<f64> {
        Some((self.reserved_cores? - self.cores.unwrap_or(0.0)).max(0.0))
    }

    /// `ci 3.1 of 8 cores, 12G of 16G`: what one machine's row hovers and its page says. The
    /// reserved half is left out where nothing reserves.
    pub fn line(&self) -> String {
        let cores = match (self.cores, self.reserved_cores) {
            (None, _) => format!("cores {NO_DATA}"),
            (Some(c), Some(r)) => format!("{} of {} cores", short(c), short(r)),
            (Some(c), None) => format!("{} cores", short(c)),
        };
        let mem = match (self.mem, self.reserved_mem) {
            (None, _) => format!("mem {NO_DATA}"),
            (Some(m), Some(r)) => format!("{} of {}", gib(m), gib(r)),
            (Some(m), None) => gib(m),
        };
        format!("{} {cores}, {mem}", self.class)
    }
}

/// Memory as the machine page says it: `118G`.
fn gib(bytes: f64) -> String {
    format!("{}G", whole(bytes / GIB))
}

/// A size and its unit: gigabytes to one place under 10G (a Pi's `0.4/1.9G`), whole under
/// 1000G, else terabytes to one place.
fn size(bytes: f64) -> (String, &'static str) {
    let g = bytes / GIB;
    if g == 0.0 {
        ("0".into(), "G")
    } else if (g * 10.0).round() < 100.0 {
        (format!("{:.1}", (g * 10.0).round() / 10.0), "G")
    } else if g.round() < 1000.0 {
        (whole(g), "G")
    } else {
        (format!("{:.1}", g / 1024.0), "T")
    }
}

/// `12/70G`, `410G/1.8T`, `3.1 of 9.8T`: two sizes with one unit when they share it.
fn pair(a: f64, b: f64, sep: &str) -> String {
    let ((x, ux), (y, uy)) = (size(a), size(b));
    if ux == uy {
        format!("{x}{sep}{y}{uy}")
    } else {
        format!("{x}{ux}{sep}{y}{uy}")
    }
}

/// A firing `HostOwnerRunaway`: one owner past its bound on a machine, and the cores it holds
/// (`cc:host_owner_cores`), none when that series is not there.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct Runaway {
    pub class: String,
    pub owner: String,
    pub cores: Option<f64>,
}

impl Runaway {
    /// `hub tmux 4.5c`, or the owner alone with no cores read.
    pub fn cell(&self) -> String {
        match self.cores {
            Some(c) => format!("{} {}c", self.owner, short(c)),
            None => self.owner.clone(),
        }
    }
}

/// One class column of the Space table: the class, its cluster total and what its note adds.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct Column {
    pub class: &'static str,
    /// The column's key in the table (`c1`..`c8`, or `other`).
    pub key: &'static str,
    pub cores: Option<f64>,
    pub mem: Option<f64>,
    /// How many machines report it.
    pub machines: u32,
    /// What the column adds: the agents' run units, the apps' busiest namespaces, the classes
    /// other holds past the cap.
    #[serde(serialize_with = "crate::display::as_text")]
    pub note: Shown,
}

/// One machine's room: its cores, its split by class, its free memory and disk and any runaway
/// owner, the Space table's row and its machine page's Space part. `cells` are the words both
/// surfaces draw, by column key (`Row::COLUMNS`), plus `top`, the busiest named class.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct HostSpace {
    pub host: String,
    pub cores: Option<f64>,
    /// Busy cores as `busy_cores` reads them.
    pub busy: Option<f64>,
    /// It has a node inventory, so its classes add up to the machine.
    pub split: bool,
    /// Every class it has a series for, in the Space's class order, `free` last.
    pub classes: Vec<Use>,
    pub mem_used: Option<f64>,
    pub mem_total: Option<f64>,
    pub disk_avail: Option<f64>,
    pub disk_size: Option<f64>,
    /// The firing runaways on it, the most cores first.
    pub runaways: Vec<Runaway>,
    pub cells: BTreeMap<&'static str, String>,
    /// The column keys drawn amber: low memory or disk, a runaway.
    pub hot: Vec<&'static str>,
    /// Cores by column key, what the sort reads.
    #[serde(skip)]
    vals: BTreeMap<&'static str, f64>,
}

impl HostSpace {
    pub fn class(&self, class: &str) -> Option<&Use> {
        self.classes.iter().find(|u| u.class == class)
    }

    /// Free memory in bytes, total less used.
    pub fn mem_free(&self) -> Option<f64> {
        Some(self.mem_total? - self.mem_used?)
    }

    /// Memory at or past `MEM_HIGH` used, the share the machines table hues by too.
    pub fn mem_low(&self) -> bool {
        matches!((self.mem_used, self.mem_total), (Some(u), Some(t)) if t > 0.0 && u / t >= MEM_HIGH)
    }

    /// The disk it prints under `DISK_LOW` free.
    pub fn disk_low(&self) -> bool {
        matches!((self.disk_avail, self.disk_size), (Some(a), Some(s)) if s > 0.0 && a / s < DISK_LOW)
    }

    /// The row of machine `m` over its classes, before the cells (`fill`).
    fn of(m: &Machine, classes: Vec<Use>, split: bool) -> Self {
        HostSpace {
            host: m.host.clone(),
            cores: m.cores,
            busy: busy_cores(m),
            split,
            classes,
            mem_used: m.mem_used,
            mem_total: m.mem_total,
            disk_avail: m.disk_avail,
            disk_size: m.disk_size,
            ..Self::default()
        }
    }

    /// The cells by column, with `columns` the Space's named class columns and `folded` the
    /// classes other's column holds beside other itself. A class with no series is `-` (none) on
    /// a machine with a split and `no data` on one without, whose classes nothing measures.
    fn fill(&mut self, columns: &[&'static str], folded: &[&'static str]) {
        let unread = if self.split { "-" } else { NO_DATA };
        let blank = || unread.to_string();
        let mut cells = BTreeMap::new();
        let mut vals = BTreeMap::new();
        cells.insert("machine", self.host.clone());
        cells.insert("cores", self.cores.map_or_else(blank, whole));
        let mut put = |key: &'static str, v: Option<f64>| {
            if let Some(v) = v {
                vals.insert(key, v);
            }
            cells.insert(key, v.map_or_else(blank, short));
        };
        put("free", self.class(FREE).and_then(|u| u.cores));
        for (key, class) in SLOTS.iter().zip(columns) {
            put(key, self.class(class).and_then(|u| u.cores));
        }
        let other: Vec<f64> = std::iter::once(OTHER_CLASS)
            .chain(folded.iter().copied())
            .filter_map(|c| self.class(c)?.cores)
            .collect();
        put("other", (!other.is_empty()).then(|| other.iter().sum()));
        for (key, v) in [("mem", self.mem_free()), ("disk", self.disk_avail)] {
            if let Some(v) = v {
                vals.insert(key, v);
            }
        }
        cells.insert("mem", pair_or(self.mem_free(), self.mem_total));
        cells.insert("disk", pair_or(self.disk_avail, self.disk_size));
        cells.insert("runaway", runaway_cell(&self.runaways));
        if let Some(c) = self.runaways.first().and_then(|r| r.cores) {
            vals.insert("runaway", c);
        }
        let top = self.top();
        cells.insert(
            "top",
            match (self.split, top.is_empty()) {
                (true, _) => top,
                (false, true) => "no split".into(),
                (false, false) => format!("{top}, no split"),
            },
        );
        self.hot = [
            ("mem", self.mem_low()),
            ("disk", self.disk_low()),
            ("runaway", !self.runaways.is_empty()),
        ]
        .into_iter()
        .filter_map(|(k, on)| on.then_some(k))
        .collect();
        self.cells = cells;
        self.vals = vals;
    }

    /// The busiest named class with its cores, a phone row's second line (`fill` adds `no split`
    /// on a machine without one); empty when none is busy.
    fn top(&self) -> String {
        self.classes
            .iter()
            .filter(|u| u.class != OTHER_CLASS && u.class != FREE)
            .filter_map(|u| Some((u.class, u.cores.filter(|c| *c > 0.0)?)))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map_or_else(String::new, |(c, v)| format!("{c} {}", short(v)))
    }
}

/// A free-of-total cell, `24/32G`, or no data when either side is unread.
fn pair_or(free: Option<f64>, total: Option<f64>) -> String {
    match (free, total) {
        (Some(f), Some(t)) => pair(f, t, "/"),
        _ => NO_DATA.to_string(),
    }
}

/// The runaway cell: `-`, the one runaway, or the biggest and how many more.
fn runaway_cell(runaways: &[Runaway]) -> String {
    match runaways {
        [] => "-".to_string(),
        [one] => one.cell(),
        [first, rest @ ..] => format!("{} +{}", first.cell(), rest.len()),
    }
}

/// The Space table (section `machines`, above the machines table), on both surfaces: one row
/// per machine that reports its cores, runaways first. The class columns are slots `c1`..`c8`
/// whose headers are `Space::labels`, so the classes come from the data and the table's keys
/// stay fixed. Runaway sits beside free, ahead of the classes, so a wide class list never pushes
/// it out of view.
impl Row for HostSpace {
    const COLUMNS: &'static [&'static str] = &[
        "machine", "cores", "free", "runaway", "c1", "c2", "c3", "c4", "c5", "c6", "c7", "c8",
        "other", "mem", "disk",
    ];
    const STATES: &'static [&'static str] = &["all", "runaway", "no split"];
    const FACETS: &'static [&'static str] = &[];
    const HIDE_EMPTY: bool = true;
    const LEAD: &'static str = "machine";
    const GLANCE: &'static [&'static str] = &["free", "mem", "runaway"];
    const TONES: &'static [(&'static str, Level)] = &[("runaway", Level::Warn)];

    fn val(&self, col: &str) -> Val {
        match col {
            "machine" => Val::word(&self.host),
            "cores" => self.cores.into(),
            _ => match self.cells.get(col) {
                Some(c) if c != "-" && c != NO_DATA => Val::Text(c.clone()),
                _ => Val::None,
            },
        }
    }
    fn rank(&self, col: &str) -> Val {
        match col {
            "machine" | "cores" => self.val(col),
            _ => self.vals.get(col).copied().into(),
        }
    }
    fn in_state(&self, s: &str) -> bool {
        match s {
            "runaway" => !self.runaways.is_empty(),
            "no split" => !self.split,
            _ => false,
        }
    }
    fn tone(&self) -> Option<(&str, Level)> {
        (!self.runaways.is_empty()).then_some(("runaway", Level::Warn))
    }
    /// A bare word finds a machine by its name, its classes and a runaway's owner.
    fn text(&self) -> String {
        let mut t = vec![self.host.clone()];
        t.extend(self.classes.iter().map(|u| u.class.to_string()));
        t.extend(self.runaways.iter().map(|r| r.owner.clone()));
        if !self.split {
            t.push("no split".into());
        }
        t.join("\n").to_lowercase()
    }
    fn link(&self, col: &str) -> Option<Link> {
        (col == "machine").then(|| Link::to(Kind::Machine, &self.host))
    }
}

/// One figure of the Space head, typed: agent-web draws it as a tile (`name`, `value`, `sub`), the
/// hub as the words `Stat::words` builds from the same three, so they never differ. `warn` is amber.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Stat {
    pub name: &'static str,
    pub value: Shown,
    /// The value's unit (`busy`, `free`), empty when the name says it.
    pub sub: Shown,
    pub warn: bool,
}

impl Stat {
    fn new(name: &'static str, value: &str, sub: &str) -> Stat {
        Stat {
            name,
            value: Shown::note(value),
            sub: Shown::sub(sub),
            warn: false,
        }
    }

    /// A figure with no reading: `no data` and no unit.
    fn unread(name: &'static str) -> Stat {
        Stat::new(name, NO_DATA, "")
    }

    /// `cores 54 of 236 busy`: the name, the value, then its unit.
    fn words(&self) -> String {
        let name = self.name.to_lowercase();
        [name.as_str(), self.value.text(), self.sub.text()]
            .into_iter()
            .filter(|w| !w.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// The cluster's Space: its total, its class columns, one row per machine and who has no split.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct Space {
    /// Cores busy, as `busy_cores` reads each machine, of the cores of the machines read.
    pub cores_busy: Option<f64>,
    pub cores: Option<f64>,
    pub mem_used: Option<f64>,
    pub mem_total: Option<f64>,
    pub disk_avail: Option<f64>,
    pub disk_size: Option<f64>,
    /// Machines with a split, of machines that report their cores.
    pub read: u32,
    pub of: u32,
    /// The machines that report but have no split (no node inventory), sorted.
    pub no_split: Vec<String>,
    /// The machines with a split but no owner reading (`cc:host_owner_cores`), sorted: their
    /// other is every busy core no class claims, with no process named behind it. Read only
    /// here: the web and the hub get `no_owner_note`.
    #[serde(skip)]
    no_owner: Vec<String>,
    /// The table's class columns: the named classes busiest first, at most `CLASS_COLUMNS`,
    /// then other with the rest folded in.
    pub columns: Vec<Column>,
    /// The named classes past the cap, which other's column holds.
    pub folded: Vec<&'static str>,
    /// Each shown column's header by key, the words both surfaces draw (a slot left empty has none).
    pub labels: BTreeMap<&'static str, &'static str>,
    /// Every machine with cores or a class series; the table shows the ones with cores (`rows`).
    #[serde(skip)]
    pub by_host: Vec<HostSpace>,
    /// The apps class by k3s namespace, busiest first.
    pub namespaces: Vec<(String, f64)>,
    /// Run units the agent sessions hold, and the units the machines take.
    pub units: Option<f64>,
    pub units_max: Option<f64>,
    /// Other's share of the busy cores the classes measure, on the machines with a split.
    pub other_share: Option<f64>,
    /// Jobs finished in 24h, a badge: what got done lives on the Job kinds table it links to.
    pub done: u32,
    pub done_link: Option<Link>,
    /// The header and other's share (amber at `OTHER_HIGH`) as the hub's one line, built from `stats`
    /// (`Space::words`), so the web does not get them; the no-split note, the no-owner note and the
    /// line of column notes, each its own line under the table.
    #[serde(skip)]
    pub head: Shown,
    /// The head as typed figures: cores, memory, disk, the machines read and other's share.
    pub stats: Vec<Stat>,
    #[serde(skip)]
    pub other_line: Shown,
    #[serde(skip)]
    pub other_warn: bool,
    pub no_split_note: Shown,
    pub no_owner_note: Shown,
    /// Each column's note led by its class (`apps: media 0.6`), kept as written: the cleaning
    /// would take a class for a `type:` head and drop it.
    pub notes: Shown,
}

impl Space {
    /// The machine's row, when it has one.
    pub fn host(&self, host: &str) -> Option<&HostSpace> {
        self.by_host.iter().find(|h| h.host == host)
    }

    /// The machine's row, or one made the same way from the machine alone when it has none.
    pub fn host_or(&self, m: &Machine) -> HostSpace {
        self.host(&m.host).cloned().unwrap_or_else(|| {
            let mut h = HostSpace::of(m, vec![], false);
            h.fill(&[], &[]);
            h
        })
    }

    /// The table's rows: every machine that reports its cores. A name with none (github-hosted,
    /// arc, unknown) is a CI seat, not a machine with room, and stays in the CI tables.
    pub fn rows(&self) -> Vec<&HostSpace> {
        self.by_host.iter().filter(|h| h.cores.is_some()).collect()
    }

    /// Fill the words: `cores 54 of 236 busy, mem 310 of 640G, disk 3.1 of 9.8T free, 17 of 19
    /// machines read` (`no data` for each reading it lacks), `other 12% of busy`, `no split:
    /// openwrt-router (no node inventory there)`, `no owner reading: mac-mini (other names no
    /// process there)`, each empty when no machine is in it, and the column notes.
    fn words(&mut self) {
        let [cores, mem, disk, read] = self.head_stats();
        self.head = Shown::note(&format!(
            "{}, {}, {}, {} {} read",
            cores.words(),
            mem.words(),
            disk.words(),
            read.value,
            read.sub
        ));
        self.stats = vec![cores, mem, disk, read];
        if let Some(s) = self.other_share {
            let mut other = Stat::new("OTHER", &format!("{}%", whole(s * 100.0)), "of busy");
            other.warn = s >= OTHER_HIGH;
            self.other_line = Shown::note(&other.words());
            self.other_warn = other.warn;
            self.stats.push(other);
        }
        let note = |hosts: &[String], name: &str, why: &str| match hosts {
            [] => String::new(),
            _ => format!("{name}: {} ({why})", hosts.join(", ")),
        };
        self.no_split_note =
            Shown::note(&note(&self.no_split, "no split", "no node inventory there"));
        self.no_owner_note = Shown::note(&note(
            &self.no_owner,
            "no owner reading",
            "other names no process there",
        ));
        self.notes = Shown::note_kept(
            &self
                .columns
                .iter()
                .filter(|c| !c.note.is_empty())
                .map(|c| format!("{}: {}", c.class, c.note.text()))
                .collect::<Vec<_>>()
                .join("; "),
        );
    }

    /// Cores busy, memory, disk free and the machines read, each `no data` without its reading.
    fn head_stats(&self) -> [Stat; 4] {
        let cores = match (self.cores_busy, self.cores) {
            (Some(b), Some(c)) => {
                Stat::new("CORES", &format!("{} of {}", short(b), whole(c)), "busy")
            }
            _ => Stat::unread("CORES"),
        };
        let mem = match (self.mem_used, self.mem_total) {
            (Some(u), Some(t)) => Stat::new("MEM", &pair(u, t, " of "), ""),
            _ => Stat::unread("MEM"),
        };
        let disk = match (self.disk_avail, self.disk_size) {
            (Some(a), Some(s)) => Stat::new("DISK", &pair(a, s, " of "), "free"),
            _ => Stat::unread("DISK"),
        };
        let read = Stat::new("READ", &format!("{} of {}", self.read, self.of), "machines");
        [cores, mem, disk, read]
    }
}

/// `busy` cores of a machine: its cores times its busy share.
pub fn busy_cores(m: &Machine) -> Option<f64> {
    Some(m.cores? * m.cpu?)
}

/// What `read` takes from the cc series.
#[derive(Default)]
struct Read {
    /// The class rules' answers, by host and class.
    by: BTreeMap<String, BTreeMap<&'static str, Use>>,
    /// The hosts with a node inventory.
    inventory: BTreeSet<String>,
    /// The hosts with an owner reading: a `cc:host_owner_cores` series that names its owner.
    owned: BTreeSet<String>,
}

/// The class rules' answers, the hosts with a node inventory and the hosts with an owner reading.
fn read(infra: &Infra) -> Read {
    let alias = infra.aliases();
    let Read {
        mut by,
        mut inventory,
        mut owned,
    } = Read::default();
    for s in infra.get("cc") {
        let name = s.label("__name__");
        let host = infra::host(&alias, s.label("host"));
        let Some(v) = s.value else { continue };
        if host.is_empty() {
            continue;
        }
        if name == "cc:host_inventory" {
            inventory.insert(host);
            continue;
        }
        if name == "cc:host_owner_cores" {
            if !s.label("owner").is_empty() {
                owned.insert(host);
            }
            continue;
        }
        let class = s.label("class");
        if !CLASS_RULES.contains(&name) || class.is_empty() {
            continue;
        }
        let class = intern(class);
        let u = by
            .entry(host)
            .or_default()
            .entry(class)
            .or_insert_with(|| Use {
                class,
                ..Use::default()
            });
        match name {
            "cc:host_class_cores" => u.cores = Some(v),
            "cc:host_class_mem_bytes" => u.mem = Some(v),
            "cc:host_class_reserved_cores" => u.reserved_cores = Some(v),
            _ => u.reserved_mem = Some(v),
        }
    }
    Read {
        by,
        inventory,
        owned,
    }
}

/// The firing `HostOwnerRunaway` alerts by host, each with the cores its owner holds
/// (`cc:host_owner_cores`), the most first. No alert series, or no `runaway` answer at all, is
/// no runaway: the rule may not be loaded yet.
fn runaways(infra: &Infra) -> HashMap<String, Vec<Runaway>> {
    let alias = infra.aliases();
    let key = |s: &crate::prom::Series| {
        (
            infra::host(&alias, s.label("host")),
            s.label("class").to_string(),
            s.label("owner").to_string(),
        )
    };
    let cores: HashMap<(String, String, String), f64> = infra
        .get("cc")
        .iter()
        .filter(|s| s.label("__name__") == "cc:host_owner_cores")
        .filter_map(|s| Some((key(s), s.value?)))
        .collect();
    let mut out: HashMap<String, Vec<Runaway>> = HashMap::new();
    for s in infra.get("runaway") {
        let k = key(s);
        if k.0.is_empty() || k.2.is_empty() {
            continue;
        }
        let r = Runaway {
            cores: cores.get(&k).copied(),
            class: k.1,
            owner: k.2,
        };
        let list = out.entry(k.0).or_default();
        if !list.contains(&r) {
            list.push(r);
        }
    }
    for list in out.values_mut() {
        list.sort_by(|a, b| {
            b.cores
                .unwrap_or(0.0)
                .total_cmp(&a.cores.unwrap_or(0.0))
                .then_with(|| a.owner.cmp(&b.owner))
        });
    }
    out
}

/// The classes in table order: the named ones by cluster cores, the most first (a tie by name),
/// then other and free.
fn order(by: &BTreeMap<String, BTreeMap<&'static str, Use>>) -> Vec<&'static str> {
    let mut total: BTreeMap<&'static str, f64> = BTreeMap::new();
    for classes in by.values() {
        for (c, u) in classes {
            *total.entry(c).or_default() += u.cores.unwrap_or(0.0);
        }
    }
    let mut named: Vec<(&'static str, f64)> = total
        .iter()
        .filter(|(c, _)| **c != OTHER_CLASS && **c != FREE)
        .map(|(c, v)| (*c, *v))
        .collect();
    named.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    let mut out: Vec<&'static str> = named.into_iter().map(|(c, _)| c).collect();
    out.extend(
        [OTHER_CLASS, FREE]
            .into_iter()
            .filter(|c| total.contains_key(c))
            .map(intern),
    );
    out
}

/// The Space of the cluster, over the machines `machines::build` made. A machine reads when it
/// has a node inventory, which is what publishes its whole split; the CI and apps classes a
/// machine without one still has are kept on its row, so its page shows them.
pub fn build(infra: &Infra, machines: &[Machine]) -> Space {
    let Read {
        by,
        inventory,
        owned,
    } = read(infra);
    let mut sp = totals(machines, &inventory);
    let order = order(&by);
    let named: Vec<&'static str> = order
        .iter()
        .copied()
        .filter(|c| *c != OTHER_CLASS && *c != FREE)
        .collect();
    let shown: Vec<&'static str> = named.iter().copied().take(CLASS_COLUMNS).collect();
    sp.folded = named.iter().copied().skip(CLASS_COLUMNS).collect();
    sp.by_host = host_rows(infra, machines, &by, &order, &inventory, &shown, &sp.folded);
    let by_ns = namespaces(infra);
    (sp.units, sp.units_max) = (
        cc_sum(infra, "cc:host_run_units"),
        cc_sum(infra, "cc:host_run_units_max"),
    );
    sp.columns = shown
        .iter()
        .zip(SLOTS)
        .map(|(c, key)| column(&sp, c, key, &by_ns))
        .collect();
    if order.contains(&OTHER_CLASS) || !sp.folded.is_empty() {
        sp.columns.push(column(&sp, OTHER_CLASS, "other", &by_ns));
    }
    sp.labels = labels(&sp.columns);
    sp.other_share = other_share(&sp.by_host);
    // No owner series anywhere is the rule not loaded, not every machine missing its owners.
    if !owned.is_empty() {
        sp.no_owner = sp
            .rows()
            .into_iter()
            .filter(|h| h.split && !owned.contains(&h.host))
            .map(|h| h.host.clone())
            .collect();
        sp.no_owner.sort();
    }
    sp.namespaces = by_ns;
    // The pools' done 24h, as `ci::glance` sums them: the glance itself is built after this.
    sp.done = infra
        .pools
        .iter()
        .map(|p| p.done.unwrap_or(0.0) as u32)
        .sum();
    sp.done_link = Some(Link::tab("infra"));
    sp.words();
    sp
}

/// The head's totals over the machines that report cores, and which of them have a split.
fn totals(machines: &[Machine], inventory: &BTreeSet<String>) -> Space {
    let mut sp = Space::default();
    let reporting: Vec<&Machine> = machines.iter().filter(|m| m.cores.is_some()).collect();
    sp.of = reporting.len() as u32;
    let sum = |f: &dyn Fn(&Machine) -> Option<f64>| -> Option<f64> {
        let v: Vec<f64> = reporting.iter().filter_map(|m| f(m)).collect();
        (!v.is_empty()).then(|| v.iter().sum())
    };
    // Each ratio's total is summed over the machines its used is, so a machine with no reading
    // never makes the cluster read emptier than it is.
    sp.cores = sum(&|m| busy_cores(m).and(m.cores));
    sp.cores_busy = sum(&busy_cores);
    sp.mem_used = sum(&|m| m.mem_used);
    sp.mem_total = sum(&|m| m.mem_used.and(m.mem_total));
    sp.disk_avail = sum(&|m| m.disk_size.and(m.disk_avail));
    sp.disk_size = sum(&|m| m.disk_avail.and(m.disk_size));
    for m in &reporting {
        if inventory.contains(&m.host) {
            sp.read += 1;
        } else {
            sp.no_split.push(m.host.clone());
        }
    }
    sp.no_split.sort();
    sp
}

/// One row per machine, and one per host with a class series but no machine row: runaways
/// first (they need a look), then by name.
fn host_rows(
    infra: &Infra,
    machines: &[Machine],
    by: &BTreeMap<String, BTreeMap<&'static str, Use>>,
    order: &[&'static str],
    inventory: &BTreeSet<String>,
    shown: &[&'static str],
    folded: &[&'static str],
) -> Vec<HostSpace> {
    let mut run = runaways(infra);
    let mut hosts: BTreeMap<String, Machine> = machines
        .iter()
        .map(|m| (m.host.clone(), m.clone()))
        .collect();
    for h in by.keys() {
        hosts.entry(h.clone()).or_insert_with(|| Machine {
            host: h.clone(),
            ..Machine::default()
        });
    }
    let mut rows: Vec<HostSpace> = hosts
        .iter()
        .map(|(host, m)| {
            let classes: Vec<Use> = by.get(host).map_or_else(Vec::new, |c| {
                order.iter().filter_map(|n| c.get(n).cloned()).collect()
            });
            let mut row = HostSpace::of(m, classes, inventory.contains(host));
            row.runaways = run.remove(host).unwrap_or_default();
            row.fill(shown, folded);
            row
        })
        .collect();
    rows.sort_by(|a, b| (a.runaways.is_empty(), &a.host).cmp(&(b.runaways.is_empty(), &b.host)));
    rows
}

/// One `cc` series summed over its hosts, None when no host has it.
fn cc_sum(infra: &Infra, name: &str) -> Option<f64> {
    let v: Vec<f64> = infra
        .get("cc")
        .iter()
        .filter(|s| s.label("__name__") == name)
        .filter_map(|s| s.value)
        .collect();
    (!v.is_empty()).then(|| v.iter().sum())
}

/// Each column key's header: the fixed columns' words, and each class slot's class.
fn labels(columns: &[Column]) -> BTreeMap<&'static str, &'static str> {
    [("machine", "machine"), ("cores", "cores"), ("free", "free")]
        .into_iter()
        .chain(columns.iter().map(|c| (c.key, c.class)))
        .chain([
            ("mem", "mem free"),
            ("disk", "disk free"),
            ("runaway", "runaway"),
        ])
        .collect()
}

/// Other over every class but free, on the machines with a split: one measurement, so a
/// machine with no split never dilutes the share with busy cores no class could claim.
fn other_share(rows: &[HostSpace]) -> Option<f64> {
    let (mut other, mut busy) = (0.0, 0.0);
    for h in rows.iter().filter(|h| h.split) {
        for u in h.classes.iter().filter(|u| u.class != FREE) {
            let c = u.cores.unwrap_or(0.0);
            busy += c;
            if u.class == OTHER_CLASS {
                other += c;
            }
        }
    }
    (busy > 0.0).then(|| other / busy)
}

/// The apps class by namespace, summed over machines, busiest first.
fn namespaces(infra: &Infra) -> Vec<(String, f64)> {
    let mut by: HashMap<&str, f64> = HashMap::new();
    for s in infra
        .get("cc")
        .iter()
        .filter(|s| s.label("__name__") == "cc:host_ns_cores")
    {
        if let Some(v) = s.value {
            *by.entry(s.label("namespace")).or_default() += v;
        }
    }
    let mut out: Vec<(String, f64)> = by.into_iter().map(|(n, v)| (n.to_string(), v)).collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out
}

/// One class column: its cores and memory summed over the machines that have it (other's with the
/// folded classes in), `None` where none does, and its note.
fn column(sp: &Space, name: &'static str, key: &'static str, by_ns: &[(String, f64)]) -> Column {
    let held: Vec<&'static str> = match name {
        OTHER_CLASS => std::iter::once(OTHER_CLASS)
            .chain(sp.folded.iter().copied())
            .collect(),
        _ => vec![name],
    };
    let rows: Vec<&Use> = sp
        .by_host
        .iter()
        .flat_map(|h| held.iter().filter_map(|c| h.class(c)))
        .collect();
    let machines = sp
        .by_host
        .iter()
        .filter(|h| held.iter().any(|c| h.class(c).is_some()))
        .count() as u32;
    let add = |f: &dyn Fn(&Use) -> Option<f64>| -> Option<f64> {
        let v: Vec<f64> = rows.iter().filter_map(|u| f(u)).collect();
        (!v.is_empty()).then(|| v.iter().sum())
    };
    let note = match name {
        "agents" => match (sp.units, sp.units_max) {
            (Some(u), Some(m)) => format!("run units {} of {}", whole(u), whole(m)),
            (Some(u), None) => format!("run units {}", whole(u)),
            _ => String::new(),
        },
        "apps" => by_ns
            .iter()
            .take(NAMESPACES)
            .map(|(n, v)| format!("{n} {}", short(*v)))
            .collect::<Vec<_>>()
            .join(", "),
        OTHER_CLASS if !sp.folded.is_empty() => format!("also holds {}", sp.folded.join(", ")),
        _ => String::new(),
    };
    Column {
        class: name,
        key,
        cores: add(&|u| u.cores),
        mem: add(&|u| u.mem),
        machines,
        note: Shown::note(&note),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machines::tests::series;
    use serde_json::json;

    fn cc(name: &str, host: &str, class: &str, v: f64) -> serde_json::Value {
        json!({"__name__": name, "host": host, "class": class, "v": v.to_string()})
    }

    fn host(name: &str, v: f64, host: &str) -> serde_json::Value {
        json!({"__name__": name, "host": host, "v": v.to_string()})
    }

    /// Two machines with a split and one without: the cc series as Prometheus answers them.
    fn rows() -> Vec<serde_json::Value> {
        let g = GIB;
        let mut rows = vec![
            host("cc:host_cores", 16.0, "razer"),
            host("cc:host_cpu_busy_ratio", 0.05, "razer"),
            host("cc:host_mem_used_bytes", 8.0 * g, "razer"),
            host("cc:host_mem_total_bytes", 32.0 * g, "razer"),
            host("cc:host_cores", 24.0, "victus"),
            host("cc:host_cpu_busy_ratio", 0.1, "victus"),
            host("cc:host_cores", 8.0, "mini"),
            host("cc:host_cpu_busy_ratio", 0.2, "mini"),
            host("cc:host_inventory", 1.0, "razer"),
            host("cc:host_inventory", 1.0, "victus"),
            json!({"__name__": "cc:host_owner_cores", "host": "razer", "class": "agents", "owner": "claude", "v": "0.5"}),
            json!({"__name__": "cc:host_owner_cores", "host": "victus", "class": "apps", "owner": "jellyfin", "v": "0.8"}),
            host("cc:host_run_units", 3.0, "razer"),
            host("cc:host_run_units_max", 5.0, "razer"),
            json!({"__name__": "cc:host_ns_cores", "host": "victus", "namespace": "media", "v": "0.6"}),
            json!({"__name__": "cc:host_ns_cores", "host": "victus", "namespace": "monitoring", "v": "0.2"}),
        ];
        for (h, class, cores, mem) in [
            ("razer", "agents", 0.5, 2.0),
            ("razer", "other", 0.3, 1.0),
            ("razer", "free", 15.2, 24.0),
            ("victus", "apps", 0.8, 6.0),
            ("victus", "other", 0.2, 1.0),
            ("victus", "free", 22.0, 40.0),
            // the machine with no inventory still has a CI reading
            ("mini", "ci", 1.0, 3.0),
        ] {
            rows.push(cc("cc:host_class_cores", h, class, cores));
            rows.push(cc("cc:host_class_mem_bytes", h, class, mem * g));
        }
        rows.push(json!({"__name__": "cc:pool_done_24h", "pool": "unity", "v": "212"}));
        rows.push(cc("cc:host_class_reserved_cores", "razer", "agents", 6.0));
        rows.push(cc("cc:host_class_reserved_cores", "victus", "apps", 1.0));
        rows
    }

    fn infra_of(rows: Vec<serde_json::Value>) -> Infra {
        let mut i = Infra {
            ok: true,
            ..Default::default()
        };
        i.instant.insert("cc", series(rows));
        i
    }

    fn infra() -> Infra {
        infra_of(rows())
    }

    fn space_of(mut i: Infra) -> Space {
        i.derive();
        i.space
    }

    fn space() -> Space {
        space_of(infra())
    }

    fn hosts(s: &Space) -> Vec<&str> {
        s.rows().iter().map(|h| h.host.as_str()).collect()
    }

    #[test]
    fn the_header_counts_the_machines_that_have_a_split() {
        let s = space();
        assert_eq!((s.read, s.of), (2, 3));
        assert_eq!(s.no_split, ["mini"]);
        assert_eq!(
            s.head,
            "cores 4.8 of 48 busy, mem 8.0 of 32G, disk no data, 2 of 3 machines read"
        );
        assert_eq!(s.no_split_note, "no split: mini (no node inventory there)");
        // The head is also typed figures, which the web draws as tiles and the line above is built from.
        let tiles: Vec<(&str, &str, &str)> = s
            .stats
            .iter()
            .map(|t| (t.name, t.value.text(), t.sub.text()))
            .collect();
        assert_eq!(
            tiles[..4],
            [
                ("CORES", "4.8 of 48", "busy"),
                ("MEM", "8.0 of 32G", ""),
                ("DISK", "no data", ""),
                ("READ", "2 of 3", "machines"),
            ]
        );
    }

    #[test]
    fn the_columns_come_from_the_class_labels_busiest_first_other_last() {
        let s = space();
        let cols: Vec<(&str, &str)> = s.columns.iter().map(|c| (c.key, c.class)).collect();
        assert_eq!(
            cols,
            [
                ("c1", "ci"),
                ("c2", "apps"),
                ("c3", "agents"),
                ("other", "other")
            ]
        );
        assert_eq!(s.labels.get("c2"), Some(&"apps"));
        assert!(!s.labels.contains_key("c4"), "an unused slot has no header");
        let razer = s.host("razer").unwrap();
        let order: Vec<&str> = razer.classes.iter().map(|u| u.class).collect();
        assert_eq!(
            order,
            ["agents", "other", "free"],
            "free closes a row's classes"
        );
        let agents = &s.columns[2];
        assert_eq!(agents.note.text(), "run units 3 of 5");
        assert_eq!(s.columns[1].note.text(), "media 0.6, monitoring 0.2");
        assert_eq!(
            s.notes,
            "apps: media 0.6, monitoring 0.2; agents: run units 3 of 5"
        );
    }

    #[test]
    fn a_class_the_owner_map_adds_gets_a_column_with_no_code_change() {
        let mut r = rows();
        r.push(cc("cc:host_class_cores", "victus", "trader", 2.5));
        let s = space_of(infra_of(r));
        assert_eq!(s.columns[0].class, "trader");
        assert_eq!(s.host("victus").unwrap().cells["c1"], "2.5");
        assert_eq!(s.host("razer").unwrap().cells["c1"], "-");
    }

    #[test]
    fn past_eight_named_classes_the_rest_fold_into_other() {
        let mut r = rows();
        for (n, c) in ["k1", "k2", "k3", "k4", "k5", "k6", "k7"].iter().zip(1..) {
            // k1 the busiest, k7 the least, all busier than ci's 1.0 but the last two
            r.push(cc("cc:host_class_cores", "victus", n, 10.0 - c as f64));
        }
        let s = space_of(infra_of(r));
        let named: Vec<&str> = s.columns.iter().map(|c| c.class).collect();
        assert_eq!(
            named,
            ["k1", "k2", "k3", "k4", "k5", "k6", "k7", "ci", "other"]
        );
        assert_eq!(s.folded, ["apps", "agents"]);
        let other = s.columns.last().unwrap();
        assert_eq!(other.note.text(), "also holds apps, agents");
        assert!((other.cores.unwrap() - (0.3 + 0.2 + 0.8 + 0.5)).abs() < 1e-9);
        // victus' other cell holds its own other plus the folded apps
        assert_eq!(s.host("victus").unwrap().cells["other"], "1.0");
        assert!(s.notes.full().contains("other: also holds apps, agents"));
    }

    #[test]
    fn a_series_with_a_class_label_but_not_a_class_rule_makes_no_class() {
        let mut r = rows();
        r.push(json!({"__name__": "cc:host_owner_cores", "host": "razer", "class": "phantom", "owner": "x", "v": "9"}));
        let s = space_of(infra_of(r));
        assert!(s.columns.iter().all(|c| c.class != "phantom"));
        assert!(s.host("razer").unwrap().class("phantom").is_none());
    }

    #[test]
    fn only_machines_that_report_cores_are_rows() {
        let mut i = infra();
        i.derive();
        let mut ms = i.machines.clone();
        for seat in ["github-hosted", "arc", "unknown"] {
            ms.push(Machine {
                host: seat.into(),
                ..Machine::default()
            });
        }
        let s = build(&i, &ms);
        assert_eq!(hosts(&s), ["mini", "razer", "victus"]);
        assert_eq!(s.of, 3, "a CI seat is not a machine read");
    }

    #[test]
    fn a_row_says_free_mem_and_disk_of_the_total() {
        let mut i = infra();
        i.derive();
        let mut ms = i.machines.clone();
        let razer = ms.iter_mut().find(|m| m.host == "razer").unwrap();
        razer.disk_avail = Some(410.0 * GIB);
        razer.disk_size = Some(1843.2 * GIB);
        let s = build(&i, &ms);
        let r = s.host("razer").unwrap();
        assert_eq!(r.cells["cores"], "16");
        assert_eq!(r.cells["free"], "15.2");
        assert_eq!(r.cells["mem"], "24/32G");
        assert_eq!(r.cells["disk"], "410G/1.8T");
        assert_eq!(r.cells["top"], "agents 0.5");
        assert_eq!(s.host("mini").unwrap().cells["mem"], NO_DATA);
        assert!(
            s.head.full().contains("disk 410G of 1.8T free"),
            "{}",
            s.head
        );
    }

    #[test]
    fn other_is_its_share_of_the_busy_cores_and_amber_past_a_tenth() {
        let s = space();
        // other 0.5 of busy 0.5 + 0.3 + 0.8 + 0.2 on the machines with a split
        assert!((s.other_share.unwrap() - 0.5 / 1.8).abs() < 1e-9);
        assert_eq!(s.other_line, "other 28% of busy");
        assert!(s.other_warn);
        let other = s.stats.last().unwrap();
        assert_eq!(
            (other.name, other.value.text(), other.warn),
            ("OTHER", "28%", true)
        );
        let mut r = rows();
        r.push(cc("cc:host_class_cores", "victus", "apps", 9.0));
        let low = space_of(infra_of(r));
        assert!(low.other_share.unwrap() < OTHER_HIGH && !low.other_warn);
    }

    #[test]
    fn a_firing_runaway_joins_its_owners_cores() {
        let mut i = infra();
        i.instant.get_mut("cc").unwrap().extend(series(vec![
            json!({"__name__": "cc:host_owner_cores", "host": "razer", "class": "agents", "owner": "hub tmux", "v": "4.5"}),
            json!({"__name__": "cc:host_owner_cores", "host": "razer", "class": "agents", "owner": "quiet", "v": "0.1"}),
        ]));
        i.instant.insert(
            "runaway",
            series(vec![
                json!({"__name__": "ALERTS", "alertname": "HostOwnerRunaway", "alertstate": "firing", "host": "razer", "class": "agents", "owner": "hub tmux", "v": "1"}),
            ]),
        );
        let s = space_of(i);
        let r = s.host("razer").unwrap();
        assert_eq!(
            r.runaways,
            [Runaway {
                class: "agents".into(),
                owner: "hub tmux".into(),
                cores: Some(4.5)
            }]
        );
        assert_eq!(r.cells["runaway"], "hub tmux 4.5c");
        assert!(r.hot.contains(&"runaway") && r.in_state("runaway"));
        assert_eq!(r.tone(), Some(("runaway", Level::Warn)));
        assert_eq!(hosts(&s)[0], "razer", "a runaway sorts first");
        assert_eq!(s.host("victus").unwrap().cells["runaway"], "-");
    }

    #[test]
    fn no_alerts_series_is_no_runaway_not_an_error() {
        let s = space();
        assert!(s.rows().iter().all(|h| h.runaways.is_empty()));
        assert!(s.rows().iter().all(|h| h.cells["runaway"] == "-"));
        assert!(s.rows().iter().all(|h| !h.in_state("runaway")));
        // A chip no row is under is left out, through the borrowed rows the surfaces hand over too.
        let rows = s.rows();
        let chips = crate::table::View::default().states(&rows);
        assert!(chips.iter().all(|c| c.state != "runaway"), "{chips:?}");
    }

    #[test]
    fn dropping_a_hosts_inventory_moves_it_under_no_split() {
        let mut i = infra();
        let cc = i.instant.get_mut("cc").unwrap();
        cc.retain(|s| !(s.label("__name__") == "cc:host_inventory" && s.label("host") == "victus"));
        let (machines, _) = crate::machines::build(&i);
        let s = build(&i, &machines);
        assert_eq!(
            s.head.full().rsplit(", ").next().unwrap(),
            "1 of 3 machines read"
        );
        assert_eq!(s.no_split, ["mini", "victus"]);
        assert!(s.host("victus").unwrap().in_state("no split"));
    }

    /// A machine with no node inventory reads no data where nothing measures it, never a dash
    /// that says none, and its second line names why; a class it does report still shows.
    #[test]
    fn a_machine_with_no_split_is_a_named_no_data_row() {
        let s = space();
        let mini = s.host("mini").unwrap();
        assert_eq!(s.labels["c1"], "ci");
        assert_eq!(mini.cells["c1"], "1.0");
        for key in ["free", "c2", "c3", "other"] {
            assert_eq!(mini.cells[key], NO_DATA, "{key}");
        }
        assert_eq!(mini.cells["top"], "ci 1.0, no split");
        // A machine with a split and no series for a class has none of it.
        let razer = s.host("razer").unwrap();
        assert_eq!(razer.cells["c1"], "-");
        assert_eq!(razer.cells["top"], "agents 0.5");
        let mut bare = HostSpace::of(&Machine::default(), vec![], false);
        bare.fill(&[], &[]);
        assert_eq!(bare.cells["top"], "no split");
    }

    /// A machine with a split but no owner reading (live, the mac-mini: no cgroups to read
    /// owners from) is named on its own note line, so its other reads as unexplained.
    #[test]
    fn a_split_with_no_owner_reading_is_named_on_its_own_note() {
        let s = space();
        assert!(s.no_owner.is_empty() && s.no_owner_note.text().is_empty());
        let drop = |host: &'static str| {
            let mut i = infra();
            let cc = i.instant.get_mut("cc").unwrap();
            cc.retain(|s| {
                !(s.label("__name__") == "cc:host_owner_cores"
                    && (host.is_empty() || s.label("host") == host))
            });
            space_of(i)
        };
        let s = drop("victus");
        assert_eq!(s.no_owner, ["victus"]);
        assert_eq!(s.no_split_note, "no split: mini (no node inventory there)");
        assert_eq!(
            s.no_owner_note.text(),
            "no owner reading: victus (other names no process there)"
        );
        // No owner series on any machine is the rule not loaded: nobody is named.
        let s = drop("");
        assert!(s.no_owner.is_empty() && s.no_owner_note.text().is_empty());
    }

    #[test]
    fn no_class_series_at_all_reads_no_data() {
        let mut i = infra();
        i.instant.get_mut("cc").unwrap().retain(|s| {
            !s.label("__name__").starts_with("cc:host_class")
                && s.label("__name__") != "cc:host_inventory"
        });
        let (machines, _) = crate::machines::build(&i);
        let s = build(&i, &machines);
        assert!(s.columns.is_empty());
        assert!(s.rows().iter().all(|h| h.classes.is_empty()));
        assert_eq!((s.read, s.of), (0, 3));
        let empty = build(&Infra::default(), &[]);
        assert_eq!(
            empty.head,
            "cores no data, mem no data, disk no data, 0 of 0 machines read"
        );
        assert!(empty.other_line.is_empty() && !empty.other_warn);
    }

    #[test]
    fn a_machines_split_lines_say_reserved_only_where_something_reserves() {
        let s = space();
        let razer = s.host("razer").unwrap();
        assert_eq!(
            razer.class("agents").unwrap().line(),
            "agents 0.5 of 6.0 cores, 2G"
        );
        assert_eq!(razer.class("other").unwrap().line(), "other 0.3 cores, 1G");
        assert!(s.host("nope").is_none());
    }

    #[test]
    fn the_done_badge_links_to_the_job_kinds() {
        let s = space();
        assert_eq!(s.done, 212);
        let link = s.done_link.expect("a link");
        assert_eq!(
            link.tab_args(),
            Some(("infra", String::new())),
            "Infra opens on Machines, where Job kinds sit under Space"
        );
    }

    #[test]
    fn a_machine_with_no_busy_reading_is_not_in_the_total_either() {
        let mut i = infra();
        i.derive();
        let mut ms = i.machines.clone();
        ms.push(Machine {
            host: "ghost".into(),
            cores: Some(100.0),
            ..Machine::default()
        });
        let with = build(&i, &ms);
        assert_eq!(
            with.cores, i.space.cores,
            "100 unread cores do not dilute the load"
        );
        assert_eq!(
            with.of,
            i.space.of + 1,
            "but the machine is counted as one that reports"
        );
    }

    #[test]
    fn the_badge_counts_what_the_glance_counts() {
        let mut i = infra();
        i.derive();
        assert_eq!(i.space.done, i.ci.glance.done);
        assert!(
            i.space.done > 0,
            "derive builds the space after the pools it counts"
        );
    }
}
