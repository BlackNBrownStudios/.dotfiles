//! A project's knowledge space: the one read behind the page's Knowledge tab, on agent-web and
//! the hub TUI. `notes projects <name> --json` owns the files and the sheet's numbers (the lab
//! dir's docs, the repo's docs, ADRs and CHANGELOG head, the agent runtime's plans, lessons,
//! sessions and outcomes, the knowledge notes that name the project, the stage, the waves, the
//! cadence); this module adds what `notes` does not own, the project's open asks (agent-ask's
//! store, read in process) and live queue items (`agent-queue`), and says the words. A source
//! that fails is named in `errors` and the rest of the space still shows. Field list: notes-cli
//! README, "The project page".

use serde::{Deserialize, Deserializer, Serialize};

use crate::boards::{self, Ask, AskSet};
use crate::display::{Notes, Shown};
use crate::queue::{self, Item};
use crate::session_actions::Runner;

/// A heading from `notes`, as a title: empty is none.
fn name<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Shown>, D::Error> {
    let s = String::deserialize(d)?;
    Ok((!s.trim().is_empty()).then(|| Shown::name(&s)))
}

/// A STATUS headline, as a note: empty is none.
fn note<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Shown>, D::Error> {
    let s = String::deserialize(d)?;
    Ok((!s.trim().is_empty()).then(|| Shown::note(&s)))
}

/// One file in a list: its path from the list's root, its first heading and its modified day.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Doc {
    pub path: String,
    /// Its first heading, as its author wrote it; none when the file has none.
    #[serde(deserialize_with = "name")]
    pub title: Option<Shown>,
    pub modified: String,
}

/// A knowledge note that names the project, and why: `path`, `frontmatter` or `body`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Note {
    pub path: String,
    #[serde(deserialize_with = "name")]
    pub title: Option<Shown>,
    /// How it names the project: `path`, `frontmatter` or `body`.
    #[serde(rename = "why")]
    pub via: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Counts {
    pub open: usize,
    pub done: usize,
    pub planned: usize,
    pub agent: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Status {
    #[serde(deserialize_with = "note")]
    pub headline: Option<Shown>,
    pub date: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WaveProgress {
    pub open: usize,
    pub done: usize,
}

/// A version on the roadmap: the open one, a later one rows are aimed at, or a shipped one.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wave {
    pub version: String,
    pub state: String,
    #[serde(deserialize_with = "crate::display::read::note")]
    pub goal: Shown,
    pub progress: WaveProgress,
}

/// The cadence the stage promises against the one the cuts measured.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Cadence {
    pub target_days: i64,
    /// Median days between the last few cuts; None with fewer than two dated cuts.
    pub measured_days: Option<i64>,
    pub cuts: usize,
    pub last_cut: Option<String>,
    pub due_on: Option<String>,
    pub due: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Registry {
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub path: Option<String>,
    pub branch: Option<String>,
    pub tag_glob: Option<String>,
    /// The prefix of the project's row ids: `ar` in `ar-123`.
    #[serde(rename = "code")]
    pub id_prefix: Option<String>,
    pub has_repo: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tracker {
    pub system: Option<String>,
    pub github: Option<String>,
    pub forgejo: Option<String>,
    pub urls: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lab {
    pub dir: String,
    pub core: Vec<Doc>,
    pub docs: Vec<Doc>,
    pub versions: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Repo {
    pub repo: String,
    /// The clone's path.
    #[serde(rename = "root")]
    pub dir: String,
    pub readme: bool,
    pub docs: Vec<Doc>,
    pub adrs: Vec<Doc>,
    /// The CHANGELOG's first lines, kept as written.
    #[serde(deserialize_with = "crate::display::read::notes_kept")]
    pub changelog_head: Vec<Shown>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lessons {
    pub path: Option<String>,
    pub count: usize,
    pub modified: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Agent {
    pub plans: Vec<Doc>,
    pub sessions: Vec<Doc>,
    pub outcomes: Vec<Doc>,
    pub lessons: Lessons,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Space {
    pub project: String,
    pub profile: String,
    pub stage: String,
    pub version: String,
    #[serde(deserialize_with = "crate::display::read::note")]
    pub goal: Shown,
    pub counts: Counts,
    pub status: Status,
    pub waves: Vec<Wave>,
    pub cadence: Cadence,
    pub registry: Registry,
    pub tracker: Tracker,
    pub lab: Lab,
    /// None for a project with no repo, or none cloned here: an empty section, never an error.
    pub repo: Option<Repo>,
    pub agent: Agent,
    pub knowledge: Vec<Note>,
    /// The project's open asks, not parked (`boards::ask_list`, `AskSet::Pending`).
    #[serde(skip_deserializing)]
    pub asks: Vec<Ask>,
    /// The project's live queue items (`agent-queue list --state active`).
    #[serde(skip_deserializing)]
    pub queue: Vec<Item>,
    #[serde(skip_deserializing)]
    pub errors: Vec<Shown>,
}

/// The cadence as a sentence: `every 14 days promised, 16 measured over 8 cuts, due 2026-12-02`.
pub fn cadence_says(c: &Cadence) -> String {
    let mut s = format!("every {} days promised", c.target_days);
    match c.measured_days {
        Some(m) => s += &format!(", {m} measured over {} cuts", c.cuts),
        None => s += ", none measured yet",
    }
    if let Some(d) = &c.due_on {
        s += &format!(", due {d}{}", if c.due { " (due now)" } else { "" });
    }
    s
}

/// The page: `notes projects <name> --json`, and the project's asks and active queue items. On a
/// runner that runs on two threads (`Runner::shared`) the three read side by side: one after the
/// other they were 1.5 s of the cold page's 2.3 s critical path on razer (ar-8853).
pub fn read(runner: &dyn Runner, name: &str) -> Result<Space, String> {
    if !crate::projects::safe_name(name) {
        return Err(format!("refusing project name {name:?}"));
    }
    let page = |r: &dyn Runner| {
        r.run(&[
            "notes".into(),
            "projects".into(),
            name.into(),
            "--json".into(),
        ])
    };
    let (out, asks, queue) = match runner.shared() {
        Some(r) => std::thread::scope(|s| {
            let asks = s.spawn(|| boards::ask_list(r, AskSet::Pending));
            let queue = s.spawn(|| queue::list(r, "active"));
            let out = page(r);
            let asks = asks.join().unwrap_or_else(|e| std::panic::resume_unwind(e));
            let queue = queue
                .join()
                .unwrap_or_else(|e| std::panic::resume_unwind(e));
            (out, asks, queue)
        }),
        None => {
            let out = page(runner)?;
            (
                Ok(out),
                boards::ask_list(runner, AskSet::Pending),
                queue::list(runner, "active"),
            )
        }
    };
    let out = out?;
    let mut s: Space =
        serde_json::from_str(&out).map_err(|e| format!("notes projects {name} --json: {e}"))?;
    let mine = |p: &str| p.eq_ignore_ascii_case(&s.project);
    s.asks = asks.into_iter().filter(|a| mine(&a.project)).collect();
    match queue {
        Ok(items) => s.queue = items.into_iter().filter(|i| mine(&i.project)).collect(),
        Err(e) => s.errors.note(format!("agent-queue list: {e}")),
    }
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Answers by argv head; its asks are the store at `.1` (none for None).
    struct Fake(
        Vec<(&'static str, Result<String, String>)>,
        Option<std::path::PathBuf>,
    );
    impl Runner for Fake {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            let head = argv.first().map(String::as_str).unwrap_or("");
            self.0
                .iter()
                .find(|(k, _)| *k == head)
                .map(|(_, v)| v.clone())
                .unwrap_or_else(|| Err(format!("no answer for {head}")))
        }
        fn asks(&self) -> Option<std::path::PathBuf> {
            self.1.clone()
        }
    }

    const PAGE: &str = r#"{"project":"garden","profile":"personal","stage":"dev","version":"v0.2.0",
        "counts":{"open":3,"done":9,"planned":1,"agent":2},
        "status":{"headline":"beds dug","date":"2026-11-20"},
        "waves":[{"version":"v0.2.0","state":"current","goal":"","progress":{"open":3,"done":9}}],
        "cadence":{"target_days":7,"measured_days":9,"cuts":4,"last_cut":"2026-11-18","due_on":"2026-11-25","due":true},
        "registry":{"type":"app","has_repo":true},
        "tracker":{"system":"board","urls":[]},
        "lab":{"dir":"/x","core":[{"path":"README.md","title":"Garden","modified":"2026-11-01"}],"docs":[],"versions":2},
        "repo":null,
        "agent":{"plans":[],"sessions":[],"outcomes":[],"lessons":{"path":null,"count":0,"modified":""}},
        "knowledge":[{"path":"projects/garden/soil.md","title":"Soil","why":"path"}]}"#;

    #[test]
    fn the_page_joins_only_this_projects_asks_and_queue_items() {
        let queue = r#"{"slug":"a-1","state":"running","project":"garden"}
{"slug":"a-2","state":"queued","project":"other"}"#;
        let store = crate::boards::TestAsks::new(
            "space",
            "G1\tgarden\t\tpending\tquestion\tDig?\nO1\tother\t\tpending\tquestion\tSow?",
        );
        let r = Fake(
            vec![
                ("notes", Ok(PAGE.into())),
                ("agent-queue", Ok(queue.into())),
            ],
            Some(store.0.clone()),
        );
        let s = read(&r, "garden").unwrap();
        assert_eq!(s.stage, "dev");
        assert_eq!(
            s.lab.core[0].title.as_ref().map(Shown::text),
            Some("Garden")
        );
        assert_eq!(s.knowledge[0].via, "path");
        assert!(s.repo.is_none());
        assert_eq!(
            s.queue.iter().map(|i| i.slug.as_str()).collect::<Vec<_>>(),
            ["a-1"]
        );
        assert_eq!(
            s.asks.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(),
            ["G1"]
        );
        assert!(s.errors.is_empty(), "{:?}", s.errors);
    }

    /// `Fake` on a runner that offers its second thread, as agent-web's and the hub's do.
    struct Shared(Fake);
    impl Runner for Shared {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            self.0.run(argv)
        }
        fn shared(&self) -> Option<&(dyn Runner + Sync)> {
            Some(self)
        }
    }

    #[test]
    fn the_side_by_side_read_joins_the_same_asks_and_queue_items_and_names_the_same_errors() {
        let queue = r#"{"slug":"a-1","state":"running","project":"garden"}
{"slug":"a-2","state":"queued","project":"other"}"#;
        let r = Shared(Fake(
            vec![
                ("notes", Ok(PAGE.into())),
                ("agent-queue", Ok(queue.into())),
            ],
            None,
        ));
        let s = read(&r, "garden").unwrap();
        assert_eq!(
            s.queue.iter().map(|i| i.slug.as_str()).collect::<Vec<_>>(),
            ["a-1"]
        );
        assert!(s.errors.is_empty(), "{:?}", s.errors);
        let r = Shared(Fake(
            vec![
                ("notes", Ok(PAGE.into())),
                ("agent-queue", Err("down".into())),
            ],
            None,
        ));
        let s = read(&r, "garden").unwrap();
        assert_eq!(s.errors.len(), 1);
        assert!(s.errors[0].full().starts_with("agent-queue list"));
        let r = Shared(Fake(
            vec![("notes", Err("no current project named 'x'".into()))],
            None,
        ));
        assert!(
            read(&r, "x").is_err(),
            "the page read's error wins over the side reads'"
        );
    }

    #[test]
    fn a_failed_queue_read_is_named_and_the_page_still_shows() {
        let r = Fake(
            vec![
                ("notes", Ok(PAGE.into())),
                ("agent-queue", Err("down".into())),
            ],
            None,
        );
        let s = read(&r, "garden").unwrap();
        assert_eq!(s.project, "garden");
        assert_eq!(s.errors.len(), 1);
        assert!(s.errors[0].full().starts_with("agent-queue list"));
    }

    #[test]
    fn a_name_notes_does_not_know_is_an_error_not_an_empty_page() {
        let r = Fake(
            vec![("notes", Err("no current project named 'x'".into()))],
            None,
        );
        assert!(read(&r, "x").is_err());
        assert!(read(&r, "../etc").is_err());
    }

    #[test]
    fn the_cadence_reads_as_promised_against_measured() {
        let s: Space = serde_json::from_str(PAGE).unwrap();
        assert_eq!(
            cadence_says(&s.cadence),
            "every 7 days promised, 9 measured over 4 cuts, due 2026-11-25 (due now)"
        );
        let none = Cadence {
            target_days: 14,
            ..Default::default()
        };
        assert_eq!(
            cadence_says(&none),
            "every 14 days promised, none measured yet"
        );
    }
}
