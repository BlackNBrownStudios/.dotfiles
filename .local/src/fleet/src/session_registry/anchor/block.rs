//! The AUTO block: what it says is read once into [`Facts`], and [`Facts::render`] turns that into
//! text with no further reads, so a test renders a block from facts it builds.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use agent_core::files::names;
use fleet_base::json::{self, Value};
use project_map::Registry;

use super::{Stores, END, START};

/// How long one `notes` or `hub` read may take before the regen goes on without it.
const READ_SECS: &str = "10"; // mechanism: keeps the Stop step bounded when notes or hub hangs; each read takes about 1 s

/// The newest plans judged for Active plans: each judgement reads a file, and this runs every Stop.
const PLANS_READ: usize = 60; // mechanism: bounds the file reads each Stop pays
/// Active plans listed.
const PLANS_SHOWN: usize = 5; // mechanism: a display length
/// Days a beta or prod status may age before it reads STALE.
const STALE_DAYS: i64 = 14; // mechanism: the lab-status cadence stages.md asks of a shipped project

pub(crate) struct Facts {
    pub home: PathBuf,
    pub plans: PathBuf,
    pub lessons: PathBuf,
    pub outcomes: PathBuf,
    /// The newest `YYYY-MM.jsonl` in the outcomes dir, by name.
    pub latest_outcomes: Option<String>,
    pub repo: String,
    /// The tracker line: `board - ...`, another system's name, or empty for none.
    pub tracker: String,
    /// The ADR dir and its newest three records, newest first.
    pub adrs: Option<(PathBuf, Vec<String>)>,
    pub lab: Lab,
    /// Both standards docs exist, so the Lab section links them.
    pub standards: bool,
    pub today: i64,
    pub active: Active,
}

pub(crate) enum Lab {
    /// No `notes` on PATH.
    NoCli,
    /// The CLI answered no page for any of the names.
    NoProject,
    /// The pages (`notes projects <name> --json`), each canonical project's type, the hub cards.
    Pages {
        pages: Vec<Value>,
        types: Vec<(String, String)>,
        cards: Vec<Value>,
    },
}

pub(crate) enum Active {
    NoDir,
    /// The dir holds no plan.
    NoPlans,
    /// The open ones among the newest [`PLANS_READ`], at most [`PLANS_SHOWN`]; empty when none is open.
    Open(Vec<String>),
}

impl Facts {
    pub(super) fn read(reg: Option<&Registry>, st: &Stores, project: &str) -> Facts {
        let outcomes = st.outcomes.join(project);
        let repo = reg
            .and_then(|r| r.repo_path(project))
            .unwrap_or_default()
            .to_string();
        let plans = st.plans.join(project);
        let docs = st.home.join(".local/src/docs");
        Facts {
            latest_outcomes: latest_outcomes(&outcomes),
            tracker: tracker(reg, project),
            adrs: adrs(&repo),
            lab: lab(reg, project),
            standards: docs.join("lifecycle.md").is_file() && docs.join("stages.md").is_file(),
            today: fleet_base::clock::today_num(),
            active: active(&plans, &st.home),
            home: st.home.clone(),
            lessons: st.lessons.join(format!("{project}.md")),
            plans,
            outcomes,
            repo,
        }
    }

    /// The whole block, markers included, ending in a newline.
    pub(crate) fn render(&self) -> String {
        let mut o = vec![START.to_string(), "## Links".into()];
        // A link is written only when its target exists: a named path that is not there reads to a
        // session as a fact, and skill-drift --docs flags it.
        let t = |p: &Path| agent_core::paths::tilde_in(&self.home, p);
        o.push(match self.plans.is_dir() {
            true => format!("- Plans:   `{}/`", t(&self.plans)),
            false => "- Plans:   _(none yet)_".into(),
        });
        o.push(match self.lessons.is_file() {
            true => format!("- Lessons: `{}`", t(&self.lessons)),
            false => "- Lessons: _(none yet)_".into(),
        });
        o.push(match (&self.latest_outcomes, self.outcomes.is_dir()) {
            (Some(l), _) => format!("- Outcomes: `{}/` (latest: `{l}`)", t(&self.outcomes)),
            (None, true) => format!("- Outcomes: `{}/`", t(&self.outcomes)),
            (None, false) => "- Outcomes: _(none yet)_".into(),
        });
        let docs = Path::new(&self.repo).join("docs");
        o.push(match !self.repo.is_empty() && docs.is_dir() {
            true => format!("- Repo docs: {}/", docs.display()),
            false => "- Repo docs: _(none)_".into(),
        });
        if let Some((dir, names)) = &self.adrs {
            o.push(format!(
                "- ADRs: `{}/` (latest: {})",
                dir.display(),
                names.join(", ")
            ));
        }
        if !self.repo.is_empty() {
            o.push(format!("- Repo: `{}`", self.repo));
        }
        if !self.tracker.is_empty() {
            o.push(format!("- Tracker: {}", self.tracker));
        }
        o.push(String::new());
        o.extend(self.lab_lines());
        o.push(String::new());
        o.push("## Active plans (most recent)".into());
        match &self.active {
            Active::NoDir => o.push("- _(no plans dir yet)_".into()),
            Active::NoPlans => o.push("- _(no plans yet)_".into()),
            Active::Open(v) if v.is_empty() => {
                o.push(format!("- _(no open plans among the newest {PLANS_READ})_"));
            }
            Active::Open(v) => o.extend(v.iter().map(|p| format!("- `{p}`"))),
        }
        o.push(END.into());
        o.join("\n") + "\n"
    }

    /// The `## Lab` section: one line per lab project the key owns and, when it owns exactly one,
    /// its STATUS line. A beta or prod project whose status is missing or older than
    /// [`STALE_DAYS`] is flagged STALE: a shipped project with a month-old "where we are" reads as
    /// current to every session.
    fn lab_lines(&self) -> Vec<String> {
        let mut o = vec!["## Lab".to_string()];
        let (pages, types, cards) = match &self.lab {
            Lab::NoCli => {
                o.push("- _(notes CLI unavailable; lab facts not read)_".into());
                return o;
            }
            Lab::NoProject => {
                o.push("- _(no lab project; `project-map add` scaffolds one)_".into());
                return o;
            }
            Lab::Pages {
                pages,
                types,
                cards,
            } => (pages, types, cards),
        };
        for p in pages {
            o.push(self.lab_row(p, types, cards, pages.len() == 1));
        }
        o.push("- Project page: `notes projects <name> --json` (docs, plans, lessons, queue, asks and knowledge notes in one place)".into());
        if self.standards {
            o.push("- Standards: `~/.local/src/docs/lifecycle.md` (each step), `~/.local/src/docs/stages.md` (each stage, by type)".into());
        }
        o
    }

    /// One lab project's line: profile, type and stage, open version, the card's state and window
    /// (`state_says`, hub_core::projects, the words every project surface says), its agent-board
    /// count, status date, cadence, knowledge notes and dir. The sheet's own open and done counts
    /// were a second number that disagreed with the card, so the line prints neither.
    fn lab_row(
        &self,
        p: &Value,
        types: &[(String, String)],
        cards: &[Value],
        only: bool,
    ) -> String {
        let agent = p.at("counts").or("agent", &Value::Num(0.0)).text();
        let dir = agent_core::paths::tilde_in(&self.home, Path::new(p.at("lab").str_at("dir")));
        let mut r = format!(
            "{}: {}, {agent} on the agent board{}{}; `{dir}/`",
            row_head(p, types),
            state_says(p, cards),
            self.status_part(p),
            row_extras(p)
        );
        let head = p.at("status").str_at("headline");
        if only && !head.is_empty() {
            r += &format!("\n  - Status: {}", clip(head, 200));
        }
        r
    }

    /// `; status <date>` or `; no status`, flagged STALE when a beta or prod project's is missing or
    /// older than [`STALE_DAYS`].
    fn status_part(&self, p: &Value) -> String {
        let stage = p.str_at("stage");
        let date = p.at("status").str_at("date");
        let mut r = match date {
            "" => "; no status".to_string(),
            d => format!("; status {d}"),
        };
        let shipped = stage == "beta" || stage == "prod";
        let old = fleet_base::clock::day_num(date).is_none_or(|d| self.today - d > STALE_DAYS);
        if shipped && old {
            r += &format!(" (STALE, over {STALE_DAYS} days at {stage})");
        }
        r
    }
}

/// `- **name** (profile, type, stage) version`, an empty part left out.
fn row_head(p: &Value, types: &[(String, String)]) -> String {
    let name = p.str_at("project");
    let ty = types
        .iter()
        .find(|(n, _)| n == name)
        .map_or("", |(_, t)| t.as_str());
    let tags: Vec<&str> = [p.str_at("profile"), ty, p.str_at("stage")]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect();
    let mut r = format!("- **{name}** ({})", tags.join(", "));
    let version = p.str_at("version");
    if !version.is_empty() {
        r += &format!(" {version}");
    }
    r
}

/// The hub card's `state_says` for this project (same name and profile), or `state not read`.
fn state_says(p: &Value, cards: &[Value]) -> String {
    cards
        .iter()
        .find(|c| {
            c.str_at("name") == p.str_at("project") && c.str_at("profile") == p.str_at("profile")
        })
        .map(|c| c.or("state_says", &Value::Null))
        .filter(|v| v.truthy())
        .map_or_else(|| "state not read".to_string(), Value::text)
}

/// The measured cadence and the knowledge-note count, each only when there is one.
fn row_extras(p: &Value) -> String {
    let mut r = String::new();
    let cadence = p.at("cadence");
    if !cadence.at("measured_days").is_null() {
        r += &format!(
            "; cuts every {}d against a {}d target",
            cadence.at("measured_days").text(),
            cadence.at("target_days").text()
        );
    }
    let notes = p.at("knowledge").items().len();
    if notes > 0 {
        let plus = if notes >= 60 { "+" } else { "" };
        r += &format!("; knowledge: {notes}{plus} notes");
    }
    r
}

/// `text` cut to `max` characters, the last three of them `...` when it was longer.
fn clip(text: &str, max: usize) -> String {
    match text.chars().count() > max {
        true => text.chars().take(max - 3).collect::<String>() + "...",
        false => text.to_string(),
    }
}

/// The tracker's system as the Links line names it: `board` with its command, empty for `none`, a
/// project with no tracker reads the registry's `default` one.
fn tracker(reg: Option<&Registry>, project: &str) -> String {
    let Some(r) = reg else { return String::new() };
    let key = if r.tracker(project).is_some() {
        project
    } else {
        "default"
    };
    let system = r.field(key, "system");
    match system.as_str() {
        "" | "none" => String::new(),
        "board" => format!("board - `notes ptask {project} --owner agent list`"),
        other => other.to_string(),
    }
}

/// The newest outcomes month by name (`YYYY-MM.jsonl`): a late re-observation touches an older
/// month, so its mtime would pick the wrong one.
fn latest_outcomes(dir: &Path) -> Option<String> {
    names(dir).into_iter().filter(|n| month_file(n)).max()
}

fn month_file(n: &str) -> bool {
    let b = n.as_bytes();
    n.len() == 13
        && n.ends_with(".jsonl")
        && b[4] == b'-'
        && b[..4].iter().chain(&b[5..7]).all(u8::is_ascii_digit)
}

/// The newest three architecture decision records, from the first of the two homes the repo has
/// (bnb-platform keeps them under docs/architecture/); a template is not one.
fn adrs(repo: &str) -> Option<(PathBuf, Vec<String>)> {
    if repo.is_empty() {
        return None;
    }
    let dir = ["docs/decisions", "docs/architecture/decisions"]
        .iter()
        .map(|d| Path::new(repo).join(d))
        .find(|d| d.is_dir())?;
    let mut v: Vec<String> = names(&dir)
        .into_iter()
        .filter(|n| {
            let digits = n.bytes().take_while(u8::is_ascii_digit).count();
            digits > 0
                && n[digits..].starts_with('-')
                && n.ends_with(".md")
                && !n.to_lowercase().contains("template")
        })
        .collect();
    v.sort_unstable_by(|a, b| b.cmp(a));
    v.truncate(3);
    Some((dir, v))
}

/// The lab facts: each lab project this key owns (itself, plus each project whose `repo` it is,
/// so the dotfiles anchor carries notes-cockpit and agent-runtime), read as its project page, the
/// one JSON the web and hub project pages draw (notes-cli docs/projects.md, "The JSON readers").
/// A name with no lab project fails the call and is left out.
fn lab(reg: Option<&Registry>, project: &str) -> Lab {
    if !crate::sandbox::on_path("notes") {
        return Lab::NoCli;
    }
    let names: Vec<String> = reg
        .map_or_else(|| vec![project.to_string()], |r| r.lab_names(project))
        .into_iter()
        .filter(|n| !n.is_empty())
        .collect();
    // Every read at once, so the Stop step waits READ_SECS at most however many projects a key owns.
    let (pages, cards) = std::thread::scope(|s| {
        let cards = s.spawn(cards);
        let reads: Vec<_> = names.iter().map(|n| s.spawn(move || page(n))).collect();
        let pages: Vec<Value> = reads
            .into_iter()
            .filter_map(|h| h.join().ok().flatten())
            .collect();
        (pages, cards.join().unwrap_or_default())
    });
    if pages.is_empty() {
        return Lab::NoProject;
    }
    let mut types: Vec<(String, String)> = Vec::new();
    for page in &pages {
        // The page names the canonical project, which an alias among the names is not.
        let canon = page.str_at("project").to_string();
        if !canon.is_empty() {
            let ty = reg.map(|r| r.inherited(&canon, "type")).unwrap_or_default();
            types.retain(|(n, _)| *n != canon);
            types.push((canon, ty));
        }
    }
    Lab::Pages {
        pages,
        types,
        cards,
    }
}

/// One lab project's page (`notes projects <name> --json`), none for a name that is no lab project.
fn page(name: &str) -> Option<Value> {
    let mut c = Command::new("timeout");
    c.args([READ_SECS, "notes", "projects", name, "--json"]);
    let out = fleet_base::output(c.stdin(Stdio::null())).ok()?;
    if !out.status.success() {
        // A key that is no lab project fails quietly; a name two orgs hold is a fault to say.
        let err = String::from_utf8_lossy(&out.stderr) + String::from_utf8_lossy(&out.stdout);
        if err.contains("exists in") {
            eprintln!("sessions anchor: {name}: {}", err.trim_end());
        }
        return None;
    }
    json::parse(&String::from_utf8_lossy(&out.stdout)).filter(|p| p.kind() == "object")
}

/// The hub's project cards (`hub projects --json`, about 1 s; `$HUB` names another hub), none when
/// it is missing or answers anything else.
fn cards() -> Vec<Value> {
    let hub = fleet_base::var_or("HUB", "hub");
    if !crate::sandbox::on_path(&hub) {
        return Vec::new();
    }
    let mut c = Command::new("timeout");
    c.args([READ_SECS, &hub, "projects", "--json"]);
    fleet_base::stdout_of(c.stdin(Stdio::null()))
        .and_then(|s| json::parse(&s))
        .map(|v| v.at("cards").items().to_vec())
        .unwrap_or_default()
}

/// The newest open plans (`plans::open`: a plan with every phase ticked, a finished one with no
/// checklist, or a superseded one is done), newest first by the plan's own age: an entry is a link
/// into `_live`, so its target's mtime is read, not the link's.
fn active(dir: &Path, home: &Path) -> Active {
    if !dir.is_dir() {
        return Active::NoDir;
    }
    let mut plans: Vec<(std::time::SystemTime, String)> = names(dir)
        .into_iter()
        .filter(|n| n.ends_with(".md") && !n.starts_with('.'))
        .filter_map(|n| Some((std::fs::metadata(dir.join(&n)).ok()?.modified().ok()?, n)))
        .collect();
    if plans.is_empty() {
        return Active::NoPlans;
    }
    plans.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let home = home.display().to_string();
    Active::Open(
        plans
            .into_iter()
            .take(PLANS_READ)
            .filter(|(_, n)| fleet_store::plans::open(&dir.join(n).display().to_string(), &home))
            .take(PLANS_SHOWN)
            .map(|(_, n)| n)
            .collect(),
    )
}
