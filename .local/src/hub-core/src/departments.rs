//! A product's department tabs and Projects > Coverage, both surfaces, from one read
//! (dashboards rule 8). Stores: pipelines from `~/.config/agentctl/departments.tsv` checked
//! against this machine, numbers from VictoriaMetrics `kb_project_number`, Marketing's outbound
//! ledger (`outbound`) and `mkt doctor`'s problems with the marketing lab, Legal from
//! `game.json` or `metadata.yaml` with each URL probed, and the stage that makes a department
//! due from stages.md. A cell is `ok` (fed, no gap), `amber` (a gap not due yet), `red` (a gap
//! its stage requires) or `off` (nothing feeds it, nothing due). Only the product's own
//! sources count: a `*` catalog row serves every product, so it is listed, never counted.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::display::Shown;
use project_map::Registry;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::links::{Kind, Link};
use crate::outbound::{self, Item};
use crate::prom::Series;
use crate::reading::{self, State};
use crate::schedules::CiState;
use crate::session_actions::Runner;
use crate::stages::{Reqs, Requirement};
use crate::table::{Row, Val};
use crate::vocab::{Level, MISSING, NOT_YET};

pub use crate::stages::Department;

/// The stage ladder, lowest first, as stages.md orders it.
const LADDER: [&str; 5] = ["draft", "dev", "alpha", "beta", "prod"];

/// The project-map types that are products: all of stages.md's departments apply to them. Any
/// other typed project (infra) has only [`INFRA_DEPARTMENTS`], the ones its base rows fill.
const PRODUCT_TYPES: [&str; 2] = ["game", "app"];

/// The departments an infra project has: its Requirements rows are the `base` ones.
const INFRA_DEPARTMENTS: [&str; 2] = ["engineering", "ops"];

/// Whether a project of project-map type `kind` has department `id`: a product has every one, any
/// other typed project engineering and ops.
pub fn applies(kind: &str, id: &str) -> bool {
    PRODUCT_TYPES.contains(&kind) || INFRA_DEPARTMENTS.contains(&id)
}

/// The trend dashboard every tab links (home-config `apps/monitoring/dashboards/kb-project.json`).
const DASHBOARD: &str = "kb-project";

/// How long one URL probe may take.
const PROBE_SECS: &str = "5";

/// A cell of the grid, worst first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Cell {
    Red,
    Amber,
    #[default]
    Off,
    Ok,
}

impl Cell {
    pub const fn word(self) -> &'static str {
        match self {
            Cell::Red => "red",
            Cell::Amber => "amber",
            Cell::Off => "off",
            Cell::Ok => "ok",
        }
    }

    pub const fn level(self) -> Level {
        match self {
            Cell::Red => Level::Bad,
            Cell::Amber => Level::Warn,
            Cell::Off | Cell::Ok => Level::Ok,
        }
    }

    /// The cell's colour on a surface: unlike `level`, an off cell is grey (neutral), not green.
    pub const fn tone(self) -> Level {
        match self {
            Cell::Off => Level::Neutral,
            c => c.level(),
        }
    }
}

/// A source's words on this machine.
const FOUND: &str = "ok";
const NOT_CLONED: &str = "not cloned";

/// A Legal check's words: met, a gap, or no check exists yet (never a failure, rule 6).
pub const MET: &str = "ok";
pub const GAP: &str = "gap";

#[derive(Clone, Debug)]
pub struct Paths {
    pub catalog: PathBuf,
    /// The agentctl conf dir a runner source names a conf in.
    pub agents: PathBuf,
    /// agentctl's state dir: `<runner>/last-outcome`.
    pub state: PathBuf,
    /// Where a skill source is deployed: `<skill>/SKILL.md`, flat or one group deep.
    pub skills: PathBuf,
    /// Where an exporter source is deployed.
    pub bin: PathBuf,
    pub home: PathBuf,
    /// `schedules-sync`'s state.json, the last runs of scheduled workflows.
    pub ci: PathBuf,
    /// The outbound ledger `mkt` writes, which Marketing lists.
    pub outbound: PathBuf,
}

impl Paths {
    /// The deployed homes; `DEPARTMENTS_CATALOG` moves the catalog and `AGENTCTL_STATE_DIR`
    /// the runner state, as their writers read them.
    pub fn from_env() -> Paths {
        let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
        Paths {
            catalog: agent_core::paths::env_path("DEPARTMENTS_CATALOG")
                .unwrap_or_else(|| home.join(".config/agentctl/departments.tsv")),
            agents: home.join(".config/agentctl/agents"),
            state: agent_core::paths::home_state_dir("AGENTCTL_STATE_DIR", "agentctl"),
            skills: home.join(".claude/skills"),
            bin: home.join(".local/bin"),
            ci: crate::schedules::state_path(&home.to_string_lossy()),
            outbound: crate::boards::outbound_dir(),
            home,
        }
    }
}

/// One catalog row: `department source kind project record`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Source {
    pub dept: String,
    pub source: String,
    pub kind: String,
    pub project: String,
    pub record: String,
}

/// The catalog's rows; a comment, a blank line or a row short of five fields is skipped.
pub fn catalog(text: &str) -> Vec<Source> {
    text.lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            (f.len() >= 5).then(|| Source {
                dept: f[0].trim().into(),
                source: f[1].trim().into(),
                kind: f[2].trim().into(),
                project: f[3].trim().into(),
                record: f[4].trim().into(),
            })
        })
        .collect()
}

/// One pipeline feeding a department, as its tab lists it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Pipe {
    pub source: String,
    pub kind: String,
    pub record: String,
    /// A `*` row: it serves every product, so it is listed but counts as no product's feed.
    pub shared: bool,
    /// `ok`, `missing` or `not cloned` on this machine.
    pub found: Cow<'static, str>,
    /// When it last ran (a runner or a scheduled workflow) or last changed (a file).
    pub last: Option<i64>,
    #[serde(deserialize_with = "crate::display::read::note")]
    pub last_says: Shown,
    /// Its last verdict in its own word (WORKED, success), empty when it has none.
    pub verdict: String,
    pub level: Level,
}

/// One item of a product's Legal checklist, with its evidence: a file or a probed URL.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Check {
    #[serde(deserialize_with = "crate::display::read::name")]
    pub item: Shown,
    /// `ok`, `gap` or `not yet`.
    pub state: Cow<'static, str>,
    #[serde(deserialize_with = "crate::display::read::note")]
    pub says: Shown,
    /// The file or URL the state was read from.
    #[serde(rename = "evidence")]
    pub evidence_ref: String,
    /// A gap's tone: bad once the stage requires Legal, warn before; ok otherwise.
    pub level: Level,
}

/// One number from `kb_project_number`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Number {
    pub metric: String,
    pub value: f64,
    #[serde(deserialize_with = "crate::display::read::note")]
    pub says: Shown,
}

/// One line of what needs the human, worst first.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Need {
    pub level: Level,
    #[serde(deserialize_with = "crate::display::read::note")]
    pub says: Shown,
}

/// One department of one product.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Dept {
    pub id: String,
    #[serde(deserialize_with = "crate::display::read::title")]
    pub title: Shown,
    #[serde(deserialize_with = "crate::display::read::sub")]
    pub question: Shown,
    pub cell: Cell,
    /// The stage that makes it due for this product's type (`beta`), when any does.
    pub due_at: Option<String>,
    /// Whether the product's stage has reached `due_at`.
    pub required: bool,
    pub needs: Vec<Need>,
    pub numbers: Vec<Number>,
    /// Why there are no numbers (`no data`, `not read: ...`); empty when there are.
    #[serde(deserialize_with = "crate::display::read::note")]
    pub numbers_says: Shown,
    pub pipes: Vec<Pipe>,
    /// Legal only: the checklist for the product's type.
    pub checks: Vec<Check>,
    /// The `kb-project` dashboard on this product; None when no Grafana is configured.
    pub grafana: Option<String>,
    /// Marketing only: the ledger's open items and what went out in 30 days, newest first.
    pub outbound: Vec<Item>,
    /// Why the ledger was not read; empty when it was.
    #[serde(deserialize_with = "crate::display::read::note")]
    pub outbound_says: Shown,
    /// Marketing only: `mkt doctor: 0 problems`, its count of this product's problems (each one
    /// a need), or why it was not read; empty on the other departments.
    #[serde(default, deserialize_with = "crate::display::read::note")]
    pub doctor_says: Shown,
}

/// One project with department tabs (a product, or infra with engineering and ops): a Coverage
/// row and its tabs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Product {
    pub profile: String,
    /// The project's name.
    #[serde(rename = "name")]
    pub project: String,
    pub stage: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub stage_rank: Option<usize>,
    pub depts: Vec<Dept>,
}

impl Dept {
    /// The needs that are not ok: the number on the department's inner tab.
    pub fn open_needs(&self) -> usize {
        self.needs.iter().filter(|n| n.level != Level::Ok).count()
    }
}

impl Product {
    /// Each department's `open_needs`, by id.
    pub fn open_needs(&self) -> BTreeMap<String, usize> {
        self.depts
            .iter()
            .map(|d| (d.id.clone(), d.open_needs()))
            .collect()
    }

    /// The sum of `open_needs`: the number on the Departments tab.
    pub fn open_total(&self) -> usize {
        self.depts.iter().map(Dept::open_needs).sum()
    }

    pub fn key(&self) -> String {
        format!("{}/{}", self.profile, self.project)
    }

    pub fn dept(&self, id: &str) -> Option<&Dept> {
        self.depts.iter().find(|d| d.id == id)
    }

    fn worst(&self) -> Cell {
        self.depts.iter().map(|d| d.cell).min().unwrap_or_default()
    }

    /// Overview's Needs you groups for the departments: one per department with a need that is
    /// not ok (kind `dept:<id>`, its items those needs, worst first), red departments before
    /// amber ones, page order within a level. Both surfaces append them after the work's groups.
    pub fn need_groups(&self) -> Vec<crate::page::NeedGroup> {
        let mut out: Vec<(Level, crate::page::NeedGroup)> = self
            .depts
            .iter()
            .filter_map(|d| {
                let mut needs: Vec<&Need> =
                    d.needs.iter().filter(|n| n.level != Level::Ok).collect();
                needs.sort_by_key(|n| n.level);
                let worst = needs.first()?.level;
                Some((
                    worst,
                    crate::page::NeedGroup {
                        kind: format!("dept:{}", d.id),
                        says: crate::display::Shown::note(&format!(
                            "{}: {}",
                            d.title.full(),
                            needs.len()
                        )),
                        items: needs.iter().map(|n| n.says.clone()).collect(),
                    },
                ))
            })
            .collect();
        out.sort_by_key(|(l, _)| *l);
        out.into_iter().map(|(_, g)| g).collect()
    }
}

impl Row for Product {
    const COLUMNS: &'static [&'static str] = &[
        "project",
        "type",
        "stage",
        "product",
        "engineering",
        "ops",
        "design",
        "analytics",
        "marketing",
        "legal",
        "support",
        "money",
    ];
    const STATES: &'static [&'static str] = &["all", "red", "amber", "off"];
    const FACETS: &'static [&'static str] = &["type", "stage"];
    const LEAD: &'static str = "project";
    const GLANCE: &'static [&'static str] = &["stage", "legal", "money"];
    const LEGEND: &'static [(&'static str, &'static str)] = &[
        (
            "ok",
            "the product's own sources feed it and none is missing",
        ),
        ("amber", "a gap its stage does not require yet"),
        (
            "red",
            "a gap, and its stage requires the department (stages.md)",
        ),
        (
            "off",
            "nothing of the product's own feeds it, and nothing is due",
        ),
    ];
    const TONES: &'static [(&'static str, Level)] = &[
        ("red", Level::Bad),
        ("amber", Level::Warn),
        ("ok", Level::Ok),
    ];

    fn val(&self, col: &str) -> Val {
        match col {
            "project" => Val::word(&self.project),
            "type" => Val::word(&self.kind),
            "stage" => Val::word(&self.stage),
            d => self
                .dept(d)
                .map_or(Val::None, |d| Val::Text(d.cell.word().into())),
        }
    }

    /// Under a chip when any of its cells is in that state.
    fn in_state(&self, s: &str) -> bool {
        self.depts.iter().any(|d| d.cell.word() == s)
    }

    fn rank(&self, col: &str) -> Val {
        match col {
            "stage" => self.stage_rank.map_or(Val::None, |r| Val::Num(r as f64)),
            "project" | "type" => self.val(col),
            d => self
                .dept(d)
                .map_or(Val::None, |d| Val::Num(d.cell as u8 as f64)),
        }
    }

    fn link(&self, col: &str) -> Option<Link> {
        match col {
            "project" => Some(Link::to(Kind::Project, self.key())),
            d if self.dept(d).is_some() => Some(Link::to(
                Kind::Project,
                format!("{}/{}/{d}", self.key(), crate::layout::DEPT_TAB),
            )),
            _ => None,
        }
    }
}

/// The grid and every product's tabs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Coverage {
    pub products: Vec<Product>,
    /// stages.md's Departments table, in its order: the grid's cell columns and each tab's words.
    pub departments: Vec<Department>,
    /// Cells in each state over the whole grid: the head's `2 red cells | 14 off cells`.
    pub red: usize,
    pub amber: usize,
    pub off: usize,
    /// Why the grid is partial or empty (a store not read), one sentence per store.
    #[serde(deserialize_with = "crate::display::read::notes")]
    pub says: Vec<Shown>,
}

impl Coverage {
    /// The product a page key names: `<profile>/<name>`, or a bare name.
    pub fn product(&self, key: &str) -> Option<&Product> {
        self.products
            .iter()
            .find(|p| p.key() == key)
            .or_else(|| self.products.iter().find(|p| p.project == key))
    }

    /// The head line both surfaces print: `2 red cells | 14 off cells` (cells, where the state tiles count products), or what could not be read.
    pub fn head(&self) -> String {
        let cells = |n: usize, state: &str| {
            agent_core::fmt::plural(n, &format!("{state} cell"), &format!("{state} cells"))
        };
        let mut parts = vec![];
        if self.red > 0 {
            parts.push(cells(self.red, "red"));
        }
        if self.amber > 0 {
            parts.push(cells(self.amber, "amber"));
        }
        parts.push(cells(self.off, "off"));
        parts.join("  |  ")
    }
}

/// What one read gathered, handed to [`build`] so a test can feed each store.
pub struct Inputs<'a> {
    pub registry: Option<&'a Registry>,
    /// The lab cards: profile, name and stage.
    pub cards: Result<Vec<(String, String, String)>, String>,
    pub catalog: Result<String, String>,
    /// stages.md: its Requirements rows and its Departments table.
    pub requirements: Result<Reqs, String>,
    pub numbers: Result<Vec<Series>, String>,
    pub ci: Option<CiState>,
    pub grafana: Option<String>,
    /// `mkt doctor`'s problem lines over the whole marketing lab, or why it was not read.
    pub doctor: Result<Vec<String>, String>,
    /// The clock a review's wait and the 30-day window are measured at.
    pub now: i64,
}

/// Reads every store and builds the grid. URL probes run in parallel through `runner`'s curl.
pub fn read(runner: &(dyn Runner + Sync), paths: &Paths) -> Coverage {
    let registry = project_map::cached();
    let (cards, requirements, numbers, doctor) = std::thread::scope(|s| {
        let cards = s.spawn(|| {
            crate::projects::stats(runner).map(|st| {
                st.into_iter()
                    .map(|c| (c.profile, c.project, c.stage))
                    .collect()
            })
        });
        let reqs = s.spawn(|| crate::stages::standard(runner));
        let nums = s.spawn(|| crate::prom::vm(runner, "kb_project_number", None));
        let doctor = s.spawn(|| {
            let (code, out) = runner.output(&crate::session_actions::argv(&["mkt", "doctor"]))?;
            doctor_answer(code, &out)
        });
        fn join<T>(r: std::thread::Result<Result<T, String>>, what: &str) -> Result<T, String> {
            r.unwrap_or_else(|_| Err(format!("{what} panicked")))
        }
        (
            join(cards.join(), "notes projects"),
            join(reqs.join(), "project-stage-check"),
            join(nums.join(), "kb_project_number"),
            join(doctor.join(), "mkt doctor"),
        )
    });
    let ci = std::fs::read_to_string(&paths.ci)
        .ok()
        .and_then(|t| crate::schedules::ci_state(&t).ok());
    let inputs = Inputs {
        registry: registry.as_deref(),
        cards,
        catalog: std::fs::read_to_string(&paths.catalog)
            .map_err(|e| format!("{}: {e}", paths.catalog.display())),
        requirements,
        numbers,
        ci,
        grafana: crate::infra::grafana(),
        doctor,
        now: chrono::Utc::now().timestamp(),
    };
    build(&inputs, paths, &|url: &str| probe(runner, url))
}

/// `mkt doctor`'s problem lines: exit 0 (clean) and 1 (a problem) print one line per problem, then
/// a count line; exit 2 is an unreadable docs dir (docs/operations/mkt.md "Verbs").
fn doctor_answer(code: i32, out: &str) -> Result<Vec<String>, String> {
    let mut lines: Vec<String> = out
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(String::from)
        .collect();
    match code {
        0 | 1 => {
            lines.pop();
            Ok(lines)
        }
        _ if lines.is_empty() => Err(format!("mkt doctor exited {code}")),
        _ => Err(lines.join("; ")),
    }
}

/// Marketing's own reads of product `key`: its outbound ledger and its `mkt doctor` lines; none
/// for another department.
#[allow(clippy::type_complexity)]
fn marketing_reads(
    dept: &str,
    paths: &Paths,
    doctor: &Result<Vec<String>, String>,
    key: &str,
) -> (
    Result<Vec<Item>, String>,
    Option<Result<Vec<String>, String>>,
) {
    if dept != "marketing" {
        return (Ok(vec![]), None);
    }
    let lines = doctor.as_ref().map(|all| doctor_lines(all, key));
    (
        outbound::read(&paths.outbound, key),
        Some(lines.map_err(Clone::clone)),
    )
}

/// The doctor lines that concern product `key`: its own (`products/<key>/...`) and the lab-wide
/// ones, every line not about another product's folder.
fn doctor_lines(all: &[String], key: &str) -> Vec<String> {
    all.iter()
        .filter(|l| {
            l.strip_prefix("products/")
                .is_none_or(|rest| rest.split(['/', ':']).next() == Some(key))
        })
        .cloned()
        .collect()
}

/// The HTTP status `url` answers with, redirects followed.
fn probe(runner: &dyn Runner, url: &str) -> Result<u16, String> {
    let out = runner.run(&crate::session_actions::argv(&[
        "curl",
        "-sS",
        "-o",
        "/dev/null",
        "-w",
        "%{http_code}",
        "-m",
        PROBE_SECS,
        "-L",
        url,
    ]))?;
    out.trim()
        .parse::<u16>()
        .ok()
        .filter(|c| *c > 0)
        .ok_or_else(|| format!("no answer from {url}"))
}

/// A probe's words: met on 2xx or 3xx.
fn probed(code: &Result<u16, String>) -> (bool, String) {
    match code {
        Ok(c) if (200..400).contains(c) => (true, format!("answers {c}")),
        Ok(c) => (false, format!("answers {c}")),
        Err(e) => (false, e.clone()),
    }
}

/// One line of `Coverage::says`: the store `what` was not read, and why.
fn unread(why: &str, what: &str) -> Shown {
    Shown::note(&State::NotRead(why.into()).sentence(what))
}

/// The grid from what each store answered.
pub fn build(
    inputs: &Inputs,
    paths: &Paths,
    probe: &(dyn Fn(&str) -> Result<u16, String> + Sync),
) -> Coverage {
    let mut out = Coverage::default();
    let Some(reg) = inputs.registry else {
        out.says.push(unread("project-map.json", "project map"));
        return out;
    };
    let cards = match &inputs.cards {
        Ok(c) => c,
        Err(e) => {
            out.says.push(unread(e, "projects"));
            return out;
        }
    };
    let rows = match &inputs.catalog {
        Ok(t) => catalog(t),
        Err(e) => {
            out.says.push(unread(e, "catalog"));
            vec![]
        }
    };
    match &inputs.requirements {
        Err(e) => out.says.push(unread(e, "requirements")),
        // An older project-stage-check sends no Departments table: say so, never a blank grid.
        Ok(r) if r.departments.is_empty() => out.says.push(unread(
            "project-stage-check sent no Departments table",
            "departments",
        )),
        Ok(_) => {}
    }
    if let Err(e) = &inputs.numbers {
        out.says.push(unread(e, "numbers"));
    }

    // The projects with department tabs, in the lab's own order: every typed one.
    let products: Vec<(&str, &str, &str, String, String)> = cards
        .iter()
        .filter_map(|(profile, name, stage)| {
            let key = reg.lookup(name).unwrap_or(name).to_string();
            let kind = reg.kind(&key)?;
            Some((profile.as_str(), name.as_str(), stage.as_str(), key, kind))
        })
        .collect();

    // Each source is looked up once, however many products list it.
    let mut found: BTreeMap<(String, String), Found> = BTreeMap::new();
    for r in &rows {
        found
            .entry((r.kind.clone(), r.source.clone()))
            .or_insert_with(|| look(paths, reg, inputs.ci.as_ref(), &r.kind, &r.source));
    }

    // The Legal evidence, then every URL it names probed once, in parallel.
    let legal: Vec<Vec<Pending>> = products
        .iter()
        .map(|(_, _, _, key, kind)| legal_checks(reg, key, kind))
        .collect();
    let urls: BTreeSet<String> = legal
        .iter()
        .flatten()
        .filter_map(|p| match p {
            Pending::Probe { url, .. } => Some(url.clone()),
            Pending::Done(_) => None,
        })
        .collect();
    let codes: BTreeMap<String, Result<u16, String>> = std::thread::scope(|s| {
        let handles: Vec<_> = urls
            .iter()
            .map(|u| (u.clone(), s.spawn(move || probe(u))))
            .collect();
        handles
            .into_iter()
            .map(|(u, h)| {
                (
                    u,
                    h.join()
                        .unwrap_or_else(|_| Err("the probe panicked".to_string())),
                )
            })
            .collect()
    });

    let numbers = inputs.numbers.as_ref().ok();
    let (departments, reqs) = inputs
        .requirements
        .as_ref()
        .map_or((&[][..], &[][..]), |r| {
            (&r.departments[..], &r.requirements[..])
        });
    out.departments = departments.to_vec();
    for ((profile, name, stage, key, kind), pending) in products.iter().zip(legal) {
        let rank = LADDER.iter().position(|s| s == stage);
        let repo = tracker_field(reg, key, "repo");
        let mut checks: Vec<Check> = pending.into_iter().map(|p| p.finish(&codes)).collect();
        let grafana = inputs.grafana.as_deref().map(|g| {
            format!(
                "{g}/d/{DASHBOARD}?var-project={}",
                crate::kube_proxy::encode(key)
            )
        });
        let depts = departments
            .iter()
            .filter(|d| applies(kind, &d.id))
            .map(|d| {
                let pipes = rows
                    .iter()
                    .filter(|r| r.dept == d.id)
                    .filter(|r| {
                        r.project == "*"
                            || r.project == *key
                            || (!repo.is_empty() && r.project == repo)
                    })
                    .map(|r| pipe(r, &found[&(r.kind.clone(), r.source.clone())]))
                    .collect();
                let nums = numbers.map(|n| numbers_of(n, key, &d.id));
                let legal = if d.id == "legal" {
                    std::mem::take(&mut checks)
                } else {
                    vec![]
                };
                let due = due_at(d, kind, reqs);
                let (ledger, doctor) = marketing_reads(&d.id, paths, &inputs.doctor, key);
                let own = Own {
                    pipes,
                    checks: legal,
                    numbers: nums,
                    ledger,
                    doctor,
                };
                dept(d, due, rank, own, grafana.clone(), inputs.now)
            })
            .collect();
        out.products.push(Product {
            profile: profile.to_string(),
            project: name.to_string(),
            stage: stage.to_string(),
            kind: kind.clone(),
            stage_rank: rank,
            depts,
        });
    }
    for p in &out.products {
        for d in &p.depts {
            match d.cell {
                Cell::Red => out.red += 1,
                Cell::Amber => out.amber += 1,
                Cell::Off => out.off += 1,
                Cell::Ok => {}
            }
        }
    }
    // Worst first; the lab's order within a state.
    out.products.sort_by_key(Product::worst);
    out
}

/// A string field of the product's project-map tracker, empty when unset.
fn tracker_field(reg: &Registry, key: &str, k: &str) -> String {
    reg.tracker(key)
        .and_then(|t| t.get(k))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// The earliest stage a requirement of `d` names for `kind`, by the ladder: a row of its `Dept`
/// that applies to every project (`base`) or to the type.
fn due_at(d: &Department, kind: &str, reqs: &[Requirement]) -> Option<usize> {
    reqs.iter()
        .filter(|r| r.dept == d.id)
        .filter(|r| r.applies.iter().any(|a| a == "base" || a == kind))
        .filter_map(|r| LADDER.iter().position(|s| *s == r.stage))
        .min()
}

/// What feeds one department of one product.
struct Own {
    pipes: Vec<Pipe>,
    checks: Vec<Check>,
    numbers: Option<Vec<Number>>,
    /// The product's outbound items, read for Marketing only.
    ledger: Result<Vec<Item>, String>,
    /// The `mkt doctor` lines that concern the product, for Marketing only.
    doctor: Option<Result<Vec<String>, String>>,
}

fn dept(
    d: &Department,
    due: Option<usize>,
    rank: Option<usize>,
    own: Own,
    grafana: Option<String>,
    now: i64,
) -> Dept {
    let Own {
        pipes,
        mut checks,
        numbers,
        ledger,
        doctor,
    } = own;
    let required = matches!((due, rank), (Some(due), Some(r)) if r >= due);
    let level = if required { Level::Bad } else { Level::Warn };
    let mut needs = vec![];
    for p in pipes.iter().filter(|p| !p.shared && p.found == MISSING) {
        needs.push(Need {
            level,
            says: Shown::note(&format!("{} {} is missing", p.kind, p.source)),
        });
    }
    for c in checks.iter_mut().filter(|c| c.state == GAP) {
        c.level = level;
        needs.push(Need {
            level,
            says: Shown::note(&format!("{}: {}", c.item.full(), c.says.full())),
        });
    }
    let (items, outbound_says) = match ledger {
        Ok(i) => (i, Shown::default()),
        Err(e) => (
            vec![],
            Shown::note(&State::NotRead(e).sentence("outbound ledger")),
        ),
    };
    needs.extend(ledger_needs(&items, now));
    let fed = pipes.iter().any(|p| !p.shared && p.found == FOUND)
        || checks.iter().any(|c| c.state == MET)
        || numbers.as_ref().is_some_and(|n| !n.is_empty())
        || !items.is_empty();
    if required && !fed && needs.is_empty() {
        needs.push(Need {
            level,
            says: Shown::note(&format!(
                "nothing of its own feeds {}, and {} requires it",
                d.title.full(),
                LADDER[due.unwrap_or_default()]
            )),
        });
    }
    // After the nothing-feeds check: a lab problem is amber and must not hide that red need.
    let doctor_says = doctor_needs(doctor, &mut needs);
    needs.sort_by_key(|n| n.level);
    let cell = cell_of(needs.first().map(|n| n.level), fed);
    Dept {
        id: d.id.clone(),
        title: Shown::title(d.title.full()),
        question: d.question.clone(),
        cell,
        due_at: due.map(|i| LADDER[i].to_string()),
        required,
        needs,
        numbers_says: numbers_says(numbers.as_deref()),
        numbers: numbers.unwrap_or_default(),
        pipes,
        checks,
        grafana,
        outbound: outbound::shown(&items, now),
        outbound_says,
        doctor_says,
    }
}

/// The worst need colors the cell: a Bad need is red, a Warn one (a stale review) amber; with
/// none, a fed department is ok and an unfed one off.
fn cell_of(worst: Option<Level>, fed: bool) -> Cell {
    match (worst, fed) {
        (Some(Level::Bad), _) => Cell::Red,
        (Some(_), _) => Cell::Amber,
        (None, true) => Cell::Ok,
        (None, false) => Cell::Off,
    }
}

/// Marketing's `mkt doctor` count, each of its lines an amber need on `needs`; empty for another
/// department, and `not read` when the doctor did not answer.
fn doctor_needs(doctor: Option<Result<Vec<String>, String>>, needs: &mut Vec<Need>) -> Shown {
    match doctor {
        None => Shown::default(),
        Some(Ok(lines)) => {
            let n = lines.len();
            needs.extend(lines.into_iter().map(|l| Need {
                level: Level::Warn,
                says: Shown::note(&format!("mkt doctor: {l}")),
            }));
            Shown::note(&format!(
                "mkt doctor: {}",
                agent_core::fmt::counted(n, "problem")
            ))
        }
        Some(Err(e)) => Shown::note(&State::NotRead(e).sentence("mkt doctor")),
    }
}

/// What NUMBERS says when it has no rows: not read, or read with no series; nothing beside rows.
fn numbers_says<T>(numbers: Option<&[T]>) -> Shown {
    match numbers {
        None => Shown::note(reading::NOT_READ),
        Some([]) => Shown::note(reading::NO_DATA),
        Some(_) => Shown::default(),
    }
}

/// What the ledger asks of the human: each draft that has waited `STALE_DAYS` on review (a
/// fresh one is on Waiting and in Outbound), and each one approved for a hand post.
fn ledger_needs(items: &[Item], now: i64) -> Vec<Need> {
    let mut out = vec![];
    for i in items {
        let what = format!("{} \"{}\" on {}", i.kind, i.title.full(), i.channel);
        match (i.state.as_ref(), i.waited_days(now)) {
            ("review", Some(w)) if w >= outbound::STALE_DAYS => out.push(Need {
                level: Level::Warn,
                says: Shown::note(&format!(
                    "{what} has waited {w} days on your review (ask {})",
                    i.ask_id
                )),
            }),
            ("approved", _) if i.verdict == "hand" => out.push(Need {
                level: Level::Warn,
                says: Shown::note(&format!(
                    "{what} is approved: post it by hand, then: mkt log {} <url>",
                    i.id
                )),
            }),
            _ => {}
        }
    }
    out
}

fn numbers_of(series: &[Series], project: &str, dept: &str) -> Vec<Number> {
    let mut out: Vec<Number> = series
        .iter()
        .filter(|s| s.label("project") == project && s.label("dept") == dept)
        .filter_map(|s| {
            let metric = s.label("metric").to_string();
            let value = s.value?;
            Some(Number {
                says: Shown::note(&number_says(value)),
                metric,
                value,
            })
        })
        .collect();
    out.sort_by(|a, b| a.metric.cmp(&b.metric));
    out
}

fn number_says(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v:.2}")
    }
}

/// A source as this machine finds it, and its last run.
#[derive(Clone, Debug, Default)]
struct Found {
    found: &'static str,
    last: Option<i64>,
    verdict: String,
}

fn pipe(r: &Source, f: &Found) -> Pipe {
    let level = match (f.found, f.verdict.to_ascii_lowercase().as_str()) {
        (MISSING, _) => Level::Bad,
        (_, "failed" | "failure" | "stalled") => Level::Bad,
        (_, "blocked" | "cancelled" | "timed_out") => Level::Warn,
        _ => Level::Ok,
    };
    Pipe {
        source: r.source.clone(),
        kind: r.kind.clone(),
        record: r.record.clone(),
        shared: r.project == "*",
        found: f.found.into(),
        last: f.last,
        last_says: Shown::note(&match (f.found, f.last) {
            (FOUND, Some(t)) if r.kind == "file" => format!("changed {}", reading::hm(t)),
            (FOUND, Some(t)) => format!("ran {}", reading::hm(t)),
            (FOUND, None) if matches!(r.kind.as_str(), "runner" | "workflow") => {
                "no run yet".into()
            }
            (FOUND, None) => String::new(),
            (w, _) => w.to_string(),
        }),
        verdict: f.verdict.clone(),
        level,
    }
}

fn mtime(p: &Path) -> Option<i64> {
    let t = std::fs::metadata(p).ok()?.modified().ok()?;
    t.duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_secs()).ok())
}

/// A source's state, the rules `tests/unit/departments_catalog.bats` checks the catalog by,
/// over the deployed paths.
fn look(paths: &Paths, reg: &Registry, ci: Option<&CiState>, kind: &str, src: &str) -> Found {
    let word = |found: &'static str| Found {
        found,
        ..Default::default()
    };
    let have = |ok: bool| word(if ok { FOUND } else { MISSING });
    match kind {
        "runner" => {
            if !paths.agents.join(format!("{src}.conf")).is_file() {
                return have(false);
            }
            let out = paths.state.join(src).join("last-outcome");
            Found {
                found: FOUND,
                last: mtime(&out),
                verdict: std::fs::read_to_string(&out)
                    .map(|t| t.trim().to_string())
                    .unwrap_or_default(),
            }
        }
        "skill" => {
            let flat = paths.skills.join(src).join("SKILL.md").is_file();
            have(flat || !glob(&paths.skills.join("*").join(src).join("SKILL.md")).is_empty())
        }
        "exporter" => have(is_executable(&paths.bin.join(src))),
        "workflow" => {
            let Some((repo, file)) = src.split_once(':') else {
                return have(false);
            };
            let Some(dir) = reg.checkout(repo) else {
                return word(NOT_CLONED);
            };
            let here = [".github/workflows", ".forgejo/workflows"]
                .iter()
                .any(|w| dir.join(w).join(file).is_file());
            if !here {
                return have(false);
            }
            let (last, verdict) = last_workflow_run(reg, ci, repo, file);
            Found {
                found: FOUND,
                last,
                verdict,
            }
        }
        "file" => {
            let (path, tag) = match src.split_once('#') {
                Some((p, t)) => (p, Some(t)),
                None => (src, None),
            };
            let full = if let Some(rest) = path.strip_prefix("~/") {
                if rest.starts_with(".notes/") && !paths.home.join(".notes").is_dir() {
                    return word(NOT_CLONED);
                }
                paths.home.join(rest)
            } else if let Some((repo, rel)) = path.split_once(':') {
                match reg.checkout(repo) {
                    Some(d) => d.join(rel),
                    None => return word(NOT_CLONED),
                }
            } else {
                return have(false);
            };
            let hits = glob(&full);
            let tagged = |p: &PathBuf| {
                tag.is_none_or(|t| {
                    std::fs::read_to_string(p).is_ok_and(|s| s.contains(&format!("`{t}`")))
                })
            };
            if hits.is_empty() || !hits.iter().all(tagged) {
                return have(false);
            }
            Found {
                found: FOUND,
                last: hits.iter().filter_map(|p| mtime(p)).max(),
                verdict: String::new(),
            }
        }
        _ => have(false),
    }
}

fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// The newest run of scheduled workflow `file` in repo key `repo`, from schedules-sync's state.
fn last_workflow_run(
    reg: &Registry,
    ci: Option<&CiState>,
    repo: &str,
    file: &str,
) -> (Option<i64>, String) {
    let slugs = reg.repos(repo);
    let Some(ci) = ci else {
        return (None, String::new());
    };
    let run = ci
        .repos
        .iter()
        .filter(|r| slugs.iter().any(|s| s.eq_ignore_ascii_case(&r.repo)))
        .flat_map(|r| &r.workflows)
        .filter(|w| Path::new(&w.path).file_name().and_then(|f| f.to_str()) == Some(file))
        .flat_map(|w| &w.runs)
        .filter_map(|r| {
            let at = crate::fleet::ts(r.created_at.as_deref()?)?;
            Some((at, r.result.clone().unwrap_or_default()))
        })
        .max_by_key(|(t, _)| *t);
    run.map_or((None, String::new()), |(t, c)| (Some(t), c))
}

/// The paths a pattern names, `*` and `?` matched within one segment.
fn glob(pattern: &Path) -> Vec<PathBuf> {
    let mut have = vec![PathBuf::new()];
    for part in pattern.components() {
        let seg = part.as_os_str().to_string_lossy();
        if !seg.contains(['*', '?']) {
            have = have.into_iter().map(|p| p.join(part)).collect();
            continue;
        }
        let mut next = vec![];
        for dir in have {
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            let mut names: Vec<String> = rd
                .filter_map(|e| e.ok()?.file_name().into_string().ok())
                .filter(|n| wild(&seg, n))
                .collect();
            names.sort();
            next.extend(names.into_iter().map(|n| dir.join(n)));
        }
        have = next;
    }
    have.into_iter().filter(|p| p.exists()).collect()
}

/// Whether `name` matches `pat`, `*` any run and `?` any one character.
fn wild(pat: &str, name: &str) -> bool {
    let (p, n): (Vec<char>, Vec<char>) = (pat.chars().collect(), name.chars().collect());
    let (mut i, mut j, mut star, mut mark) = (0, 0, None, 0);
    while j < n.len() {
        if i < p.len() && (p[i] == '?' || p[i] == n[j]) {
            i += 1;
            j += 1;
        } else if i < p.len() && p[i] == '*' {
            star = Some(i);
            mark = j;
            i += 1;
        } else if let Some(s) = star {
            i = s + 1;
            mark += 1;
            j = mark;
        } else {
            return false;
        }
    }
    p[i..].iter().all(|c| *c == '*')
}

/// A Legal item: settled from its file, or a URL still to probe.
enum Pending {
    Done(Check),
    Probe { item: &'static str, url: String },
}

impl Pending {
    fn finish(self, codes: &BTreeMap<String, Result<u16, String>>) -> Check {
        match self {
            Pending::Done(c) => c,
            Pending::Probe { item, url } => {
                let (ok, says) = codes
                    .get(&url)
                    .map_or((false, reading::NOT_READ.to_string()), probed);
                Check {
                    item: Shown::name(item),
                    state: if ok { MET } else { GAP }.into(),
                    says: Shown::note(&says),
                    evidence_ref: url,
                    ..Default::default()
                }
            }
        }
    }
}

fn settled(item: &'static str, state: &'static str, says: &str, evidence: &str) -> Pending {
    Pending::Done(Check {
        item: Shown::name(item),
        state: state.into(),
        says: Shown::note(says),
        evidence_ref: evidence.to_string(),
        ..Default::default()
    })
}

/// A URL item: probed when the key is set, a gap naming the key when it is not.
fn url_item(item: &'static str, key: &str, url: Option<String>, file: &str) -> Pending {
    match url.filter(|u| u.starts_with("https://") || u.starts_with("http://")) {
        Some(url) => Pending::Probe { item, url },
        None => settled(item, GAP, &format!("no {key} in {file}"), file),
    }
}

/// The Legal checklist for one product, from the files that hold its facts today: none when
/// the product has no store file yet (its tab then says what is due, not what fails).
fn legal_checks(reg: &Registry, key: &str, kind: &str) -> Vec<Pending> {
    let (repo, path) = (
        tracker_field(reg, key, "repo"),
        tracker_field(reg, key, "path"),
    );
    let licences = settled("licences", NOT_YET, "no licence check exists yet", "");
    match kind {
        "game" => {
            let Some(dir) = reg.checkout(if repo.is_empty() { key } else { &repo }) else {
                return vec![];
            };
            // The store id is the game folder's name, lowercased (stages.md, Content rating).
            let id = Path::new(&path)
                .file_name()
                .and_then(|f| f.to_str())
                .map_or_else(|| key.to_string(), str::to_ascii_lowercase);
            let game = dir.join("store").join(&id).join("game.json");
            let Ok(text) = std::fs::read_to_string(&game) else {
                return vec![];
            };
            let rel = format!("store/{id}/game.json");
            let v: Value = serde_json::from_str(&text).unwrap_or_default();
            let studio: Value = std::fs::read_to_string(dir.join("store/studio.json"))
                .ok()
                .and_then(|t| serde_json::from_str(&t).ok())
                .unwrap_or_default();
            let url = |k: &str| studio.get(k).and_then(Value::as_str).map(str::to_string);
            let count = |p: &str| v.pointer(p).and_then(Value::as_array).map(Vec::len);
            vec![
                match count("/rating/answers") {
                    Some(n) if n > 0 => settled("rating", MET, &format!("{n} answers"), &rel),
                    _ => settled("rating", GAP, "rating.answers is empty", &rel),
                },
                match count("/data/collected") {
                    Some(n) => settled("data collected", MET, &format!("{n} kinds"), &rel),
                    None => settled("data collected", GAP, "data.collected is absent", &rel),
                },
                url_item(
                    "privacy",
                    "privacyUrl",
                    url("privacyUrl"),
                    "store/studio.json",
                ),
                url_item("terms", "termsUrl", url("termsUrl"), "store/studio.json"),
                licences,
            ]
        }
        "app" => {
            let Some(dir) = (!repo.is_empty()).then(|| reg.checkout(&repo)).flatten() else {
                return vec![];
            };
            // An empty path is the repo root, where a format! would make the path absolute.
            let rel = Path::new(&path).join("mobile/metadata.yaml");
            let Ok(text) = std::fs::read_to_string(dir.join(&rel)) else {
                return vec![];
            };
            let rel = rel.to_string_lossy();
            let url = |k: &str| yaml_scalar(&text, k);
            vec![
                url_item("privacy", "privacyUrl", url("privacyUrl"), &rel),
                url_item("support", "supportUrl", url("supportUrl"), &rel),
                url_item("terms", "termsUrl", url("termsUrl"), &rel),
                licences,
            ]
        }
        _ => vec![],
    }
}

/// A top-level `key: value` of a YAML file, a ` #` comment and quotes dropped; enough for
/// metadata.yaml's URLs.
fn yaml_scalar(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let v = l.strip_prefix(key)?.strip_prefix(':')?;
        let v = v.split(" #").next().unwrap_or(v).trim();
        let v = v.trim_matches(|c| c == '\'' || c == '"');
        (!v.is_empty()).then(|| v.to_string())
    })
}

#[cfg(test)]
mod tests;
