//! One project's chain from idea to verified, read when its card is opened (dashboards rule 10):
//! per epic its brief, plans and phases, leaf rows, queue items, PRs and derived step, and per
//! project the flow counts and the rows and plans linked to no epic. `fleet-bench epics --json`
//! owns the join and derives every step; this module only types it and says the flow line, so
//! agent-web and the hub TUI print the same words and compute nothing.

use serde::{Deserialize, Serialize};

use crate::session_actions::Runner;

/// How many of each artifact the project has, in chain order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Flow {
    pub ideas: u32,
    pub briefs: u32,
    pub plans: u32,
    pub epics: u32,
    pub rows: u32,
    pub landed: u32,
    pub verified: u32,
}

/// Open rows with no epic above them, and active queue items whose plan names no epic.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Unlinked {
    /// The open rows' ids.
    #[serde(rename = "rows")]
    pub row_ids: Vec<String>,
    pub plans: Vec<String>,
}

/// A plan whose `epic:` line names the epic: its phases ticked of total, the open ones by name,
/// and how many of those an active queue item carries.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Plan {
    pub file: String,
    pub done: u32,
    pub total: u32,
    /// The open phases by name.
    #[serde(deserialize_with = "crate::display::read::notes")]
    pub open: Vec<crate::display::Shown>,
    pub queued: u32,
}

/// A leaf row under the epic (through `#of/`, up to three levels).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Row {
    pub id: String,
    pub kind: String,
    #[serde(deserialize_with = "crate::display::read::title")]
    pub title: crate::display::Shown,
    pub size: String,
    pub state: String,
    pub prs: Vec<String>,
}

/// A queue item made from one of the epic's rows.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    pub slug: String,
    pub state: String,
    pub pr: Option<String>,
    /// The row's id.
    #[serde(rename = "row")]
    pub row_id: String,
}

/// The epic's finish estimate, epoch seconds; `cal_p50` once its basis has scored epics.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Eta {
    pub p50: i64,
    pub slow: i64,
    /// The method the estimate came from (`queue`, `pace`, `project-median(232) x1.12`).
    #[serde(rename = "basis")]
    pub eta_basis: String,
    pub cal_p50: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Epic {
    pub id: String,
    #[serde(deserialize_with = "crate::display::read::title")]
    pub title: crate::display::Shown,
    /// The system it builds, the area in its `epic(<system>):` row; empty from an older reader.
    pub system: String,
    pub version: String,
    /// `open` or `closed`.
    pub state: String,
    pub verified: bool,
    pub proof: String,
    pub open: u32,
    pub done: u32,
    pub open_weight: u32,
    pub done_weight: u32,
    /// `epic`, `brief`, `plan`, `rows`, `landed` or `verified`: derived, never stored.
    #[serde(rename = "step")]
    pub chain_step: String,
    /// The brief's path.
    #[serde(rename = "brief")]
    pub brief_path: Option<String>,
    pub plans: Vec<Plan>,
    pub rows: Vec<Row>,
    pub items: Vec<Item>,
    pub prs: Vec<String>,
    pub eta: Option<Eta>,
    /// Why an open epic has no ETA.
    #[serde(deserialize_with = "crate::display::read::note_opt")]
    pub no_eta: Option<crate::display::Shown>,
    /// `on track` or `behind` its frozen baseline, once it has one.
    pub track: Option<String>,
    /// Whole hours since the epic last moved (`fleet-bench epics --json`'s idle fields).
    pub idle_h: Option<f64>,
    /// Whether epic_idle_h grades it: open, an open agent row, no item running.
    pub idle_counts: bool,
    /// The steps from its head row to what holds it (`ask <id>`, `review <slug>`, ...).
    pub blocked_by: Vec<String>,
}

/// One project's chain.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Chain {
    pub project: String,
    pub profile: String,
    pub repo: String,
    pub flow: Flow,
    pub unlinked: Unlinked,
    pub epics: Vec<Epic>,
}

#[derive(Deserialize)]
struct Out {
    #[serde(default)]
    projects: Vec<Chain>,
}

/// `fleet-bench epics --json` with `extra` after it, parsed.
fn read_all(runner: &dyn Runner, extra: &[&str]) -> Result<Vec<Chain>, String> {
    let mut argv: Vec<String> = ["fleet-bench", "epics", "--json"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    argv.extend(extra.iter().map(|s| s.to_string()));
    let out = runner.run(&argv)?;
    let o: Out =
        serde_json::from_str(&out).map_err(|e| format!("fleet-bench epics --json: {e}"))?;
    Ok(o.projects)
}

/// `fleet-bench epics --json`: every project's chain, for the Deliverables table.
pub fn all(runner: &dyn Runner) -> Result<Vec<Chain>, String> {
    read_all(runner, &[])
}

/// `fleet-bench epics --json --project <name>`. A project the reader does not list (no roadmap,
/// or no such name) is an error that says so, never an empty chain.
pub fn chain(runner: &dyn Runner, name: &str) -> Result<Chain, String> {
    if !crate::projects::safe_name(name) {
        return Err(format!("refusing project name {name:?}"));
    }
    pick(&read_all(runner, &["--project", name])?, name)
}

/// The chain of `name` among `chains`, as `chain` reads it: a project not there is an error that
/// says so. agent-web takes a project page's chain from its one kept `all` read with this.
pub fn pick(chains: &[Chain], name: &str) -> Result<Chain, String> {
    chains
        .iter()
        .find(|c| c.project == name)
        .cloned()
        .ok_or_else(|| format!("fleet-bench epics lists no project {name}"))
}

/// An open ask that holds an idle epic: `epic` is the one idle longest when several wait on it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct IdleAsk {
    pub ask: String,
    pub epic: String,
    pub idle_h: u64,
}

/// The asks named in `blocked_by` of an epic that epic_idle_h grades and that has idled past
/// `max` hours, one per ask, ordered by ask id. An ask holding such an epic holds work, so the
/// needs pager pages it instead of leaving it in the daily Decisions batch (ar-11606).
pub fn idle_asks(chains: &[Chain], max: f64) -> Vec<IdleAsk> {
    let mut by_ask: std::collections::BTreeMap<String, IdleAsk> = Default::default();
    let idle = chains
        .iter()
        .flat_map(|c| &c.epics)
        .filter(|e| e.idle_counts);
    for e in idle.filter(|e| e.idle_h.is_some_and(|h| h > max)) {
        let h = e.idle_h.unwrap_or_default() as u64;
        let asks = e.blocked_by.iter().filter_map(|s| s.strip_prefix("ask "));
        for id in asks.filter_map(|a| a.split(',').next()) {
            let hold = by_ask.entry(id.to_string()).or_insert_with(|| IdleAsk {
                ask: id.to_string(),
                epic: e.id.clone(),
                idle_h: h,
            });
            if h > hold.idle_h {
                (hold.epic, hold.idle_h) = (e.id.clone(), h);
            }
        }
    }
    by_ask.into_values().collect()
}

/// The mockup's Flow line: `ideas 4 | briefs 2 | plans 3 | epics 5 | rows 38 | landed 2 | verified 1`.
pub fn flow_line(f: &Flow) -> String {
    format!(
        "ideas {} | briefs {} | plans {} | epics {} | rows {} | landed {} | verified {}",
        f.ideas, f.briefs, f.plans, f.epics, f.rows, f.landed, f.verified
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed(&'static str, std::cell::RefCell<Vec<String>>);
    impl Runner for Fixed {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            *self.1.borrow_mut() = argv.to_vec();
            Ok(self.0.into())
        }
    }

    // trimmed from a live `fleet-bench epics --json --project agent-runtime`, with the fields
    // this module does not type (pace, accuracy, baseline, score) left in to prove they are skipped
    const OUT: &str = r#"{"made_epoch":1793984926,"projects":[{"project":"agent-runtime","profile":"personal","repo":"dotfiles",
      "pace":{"P":1344,"S":900,"basis":"project-median(232) x1.12"},
      "flow":{"ideas":19,"briefs":2,"plans":1,"epics":1,"rows":13,"landed":0,"verified":0},
      "unlinked":{"rows":["ar-10","ar-100"],"plans":["/p/i-think-it-s-snug-cupcake.md"]},
      "accuracy":{"scored":0,"median_ratio":null},
      "epics":[{"id":"ar-374","title":"one project page","version":"","state":"open","verified":false,"proof":"",
        "open":9,"done":4,"open_weight":16,"done_weight":4,"progress":0.2,"step":"rows","brief":"/b/brief.md",
        "plans":[{"file":"/p/humble-flurry.md","done":4,"total":8,"open":["P3 join"],"queued":4}],
        "rows":[{"id":"ar-405","kind":"untyped","title":"P2","size":"s","state":"done","prs":["1093"]}],
        "items":[{"slug":"x-p4","state":"running","pr":null,"row":"ar-439"},{"slug":"x-p3","state":"done","pr":"o/r#1149","row":"ar-438"}],
        "prs":["1093","o/r#1149"],
        "eta":{"p50":1794003682,"slow":1794003682,"basis":"queue","scheduled":4,"unscheduled":5,"factor":null,"cal_p50":null},
        "no_eta":null,"baseline":null,"track":null,"score":null}]}]}"#;

    #[test]
    fn the_chain_reads_one_project_from_fleet_bench_and_types_its_join() {
        let r = Fixed(OUT, Default::default());
        let c = chain(&r, "agent-runtime").unwrap();
        // agent-web keeps every chain across a restart, so a chain reads back whole.
        crate::assert_reads_back(&c);
        assert_eq!(
            *r.1.borrow(),
            [
                "fleet-bench",
                "epics",
                "--json",
                "--project",
                "agent-runtime"
            ]
        );
        assert_eq!(c.flow.rows, 13);
        assert_eq!(c.unlinked.row_ids, ["ar-10", "ar-100"]);
        assert_eq!(c.unlinked.plans.len(), 1);
        let e = &c.epics[0];
        assert_eq!((e.id.as_str(), e.chain_step.as_str()), ("ar-374", "rows"));
        assert_eq!(e.brief_path.as_deref(), Some("/b/brief.md"));
        assert_eq!(e.plans[0].open, ["P3 join"]);
        assert_eq!((e.plans[0].done, e.plans[0].total), (4, 8));
        assert_eq!(e.rows[0].prs, ["1093"]);
        assert_eq!(e.items[0].pr, None);
        assert_eq!(e.items[1].pr.as_deref(), Some("o/r#1149"));
        assert_eq!(e.eta.as_ref().unwrap().p50, 1794003682);
        assert_eq!(e.track, None);
    }

    fn idle_chain(epics: &str) -> Vec<Chain> {
        let doc = format!(r#"{{"projects":[{{"project":"p","epics":[{epics}]}}]}}"#);
        serde_json::from_str::<Out>(&doc).unwrap().projects
    }

    #[test]
    fn an_ask_blocking_an_epic_idle_past_the_bar_is_found_once_with_the_longest_idle() {
        let c = idle_chain(
            r#"{"id":"e1","idle_h":182,"idle_counts":true,"blocked_by":["after x","ask Mht, parked to 12-30 09:00"]},
               {"id":"e2","idle_h":200,"idle_counts":true,"blocked_by":["ask Mht"]},
               {"id":"e3","idle_h":300,"idle_counts":false,"blocked_by":["ask Off"]},
               {"id":"e4","idle_h":10,"idle_counts":true,"blocked_by":["ask Fresh"]},
               {"id":"e5","idle_h":90,"idle_counts":true,"blocked_by":["review r1 (o/r#1)"]}"#,
        );
        let want = IdleAsk {
            ask: "Mht".into(),
            epic: "e2".into(),
            idle_h: 200,
        };
        assert_eq!(idle_asks(&c, 24.0), [want]);
    }

    #[test]
    fn a_project_fleet_bench_does_not_list_is_an_error_not_an_empty_chain() {
        let r = Fixed(r#"{"made_epoch":1,"projects":[]}"#, Default::default());
        let e = chain(&r, "nosuch").unwrap_err();
        assert!(e.contains("no project nosuch"), "{e}");
        let r = Fixed("not json", Default::default());
        assert!(chain(&r, "agent-runtime")
            .unwrap_err()
            .contains("fleet-bench epics"));
    }

    #[test]
    fn a_name_that_could_be_a_flag_never_reaches_the_command() {
        let r = Fixed(OUT, Default::default());
        for bad in ["", "--all", "a b", "../x"] {
            assert!(chain(&r, bad).is_err(), "{bad}");
        }
        assert!(r.1.borrow().is_empty());
    }
}
