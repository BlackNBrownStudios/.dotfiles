//! Log's "Sessions with a time record": the sessions a day-log record's `bench` lists, each with
//! the hours it worked, waited and stalled, its merges, CI reds and peak context. `fleet-bench
//! sessions --json` writes them into the record; this reads them as a table on the shared table
//! (docs/dashboards.md rule 7), so the day's sessions filter by phase, state and name, and
//! describes it once (`section`): hub-tui `pagedraw.rs` and agent-web `page.js` draw it.

use crate::display::Shown;
use crate::table::{Row, Sum, Summary, Val};
use crate::view::{Cell, Col, Head, Part, Row as ViewRow, Section, Table, Tone};
use crate::vocab::Level;
use serde_json::Value;

/// One session of the record's `bench.sessions`. Every figure may be missing in an older record.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BenchSession {
    /// The tmux target, `lab/unity-core-playground-agent-4:1`.
    pub target: String,
    pub plan: Option<String>,
    /// What the session works on: its plan's heading, else the plan's file name; blank with no plan.
    pub name: Shown,
    pub phase: Option<String>,
    pub prs_merged: Option<f64>,
    pub working_h: Option<f64>,
    pub waiting_h: Option<f64>,
    pub stalled_h: Option<f64>,
    pub ci_reds: Option<f64>,
    pub peak_k: Option<f64>,
    pub cost_usd: Option<f64>,
}

impl BenchSession {
    /// The row's words: the plan's name, else the plan, else the last part of the target.
    pub fn what(&self) -> String {
        if !self.name.is_empty() {
            return self.name.full().to_string();
        }
        match self.plan.as_deref() {
            Some(p) => p.to_string(),
            None => self.target.rsplit('/').next().unwrap_or("").to_string(),
        }
    }

    /// One entry of `bench.sessions`, field by field: a figure or name of the wrong type is a
    /// blank one, so an odd field does not drop the session. The record writes a session with no
    /// plan as plan `-`, phase `-/-`: both are blank here. Only a non-object is no session.
    fn read(v: &Value) -> Option<Self> {
        let o = v.as_object()?;
        let text = |k: &str| o.get(k).and_then(Value::as_str).map(str::to_string);
        let known = |k: &str| text(k).filter(|s| !s.trim_matches(['-', '/']).is_empty());
        let num = |k: &str| o.get(k).and_then(Value::as_f64);
        Some(Self {
            target: text("target").unwrap_or_default(),
            plan: known("plan"),
            name: Shown::default(),
            phase: known("phase"),
            prs_merged: num("prs_merged"),
            working_h: num("working_h"),
            waiting_h: num("waiting_h"),
            stalled_h: num("stalled_h"),
            ci_reds: num("ci_reds"),
            peak_k: num("peak_k"),
            cost_usd: num("cost_usd"),
        })
    }

    fn has(v: Option<f64>) -> bool {
        v.is_some_and(|n| n > 0.0)
    }
}

/// The record's sessions, costliest first, each named by its plan (`plans::named`). A session
/// that is not an object is left out, and a record with no bench has none.
pub fn sessions(rec: &Value) -> Vec<BenchSession> {
    let mut ss: Vec<BenchSession> = rec["bench"]["sessions"]
        .as_array()
        .map(|a| a.iter().filter_map(BenchSession::read).collect())
        .unwrap_or_default();
    for s in &mut ss {
        if let Some(p) = s.plan.as_deref() {
            s.name = Shown::name(&crate::plans::named(&crate::plans::path(p)));
        }
    }
    ss.sort_by(|a, b| {
        b.cost_usd
            .unwrap_or(0.0)
            .total_cmp(&a.cost_usd.unwrap_or(0.0))
    });
    ss
}

/// The chips are the sessions worth a look: one that stalled, one with a CI red, one that merged.
impl Row for BenchSession {
    const COLUMNS: &'static [&'static str] = &[
        "name", "phase", "prs", "working", "waiting", "stalled", "reds", "ctx", "session",
    ];
    const STATES: &'static [&'static str] = &["all", "merged", "stalled", "red"];
    const FACETS: &'static [&'static str] = &["phase"];
    const KEY: &'static [&'static str] = &["name", "session"];
    const SUMS: &'static [(&'static str, Sum)] = &[("prs", Sum::Count), ("reds", Sum::Count)];
    const LEAD: &'static str = "name";
    const GLANCE: &'static [&'static str] = &["phase", "prs", "working"];
    const LEGEND: &'static [(&'static str, &'static str)] = &[
        ("merged", "the session merged at least one PR"),
        ("stalled", "the session sat stalled for some of the day"),
        ("red", "a CI run of the session's PRs failed"),
    ];

    fn val(&self, col: &str) -> Val {
        match col {
            "name" => Val::word(&self.what()),
            "phase" => self.phase.as_deref().map_or(Val::None, Val::word),
            "prs" => self.prs_merged.into(),
            "working" => self.working_h.into(),
            "waiting" => self.waiting_h.into(),
            "stalled" => self.stalled_h.into(),
            "reds" => self.ci_reds.into(),
            "ctx" => self.peak_k.into(),
            "session" => Val::word(&self.target),
            _ => Val::None,
        }
    }

    fn in_state(&self, state: &str) -> bool {
        match state {
            "merged" => Self::has(self.prs_merged),
            "stalled" => Self::has(self.stalled_h),
            "red" => Self::has(self.ci_reds),
            _ => false,
        }
    }

    /// A bare word searches the name, the plan, the phase and the target; a figure is not text.
    fn text(&self) -> String {
        [
            self.what(),
            self.plan.clone().unwrap_or_default(),
            self.phase.clone().unwrap_or_default(),
            self.target.clone(),
        ]
        .join("\n")
        .to_lowercase()
    }

    /// A stall and a CI red each need a look, amber both: `vocab::tone` alone would paint red red.
    fn tone(&self, chip: &str) -> Option<Level> {
        matches!(chip, "stalled" | "red").then_some(Level::Warn)
    }
}

/// The columns, each with when it gives way on a narrow terminal; the name takes the room left.
fn cols() -> Vec<Col> {
    vec![
        Col::new("name", "what", false, 0).flex(16),
        Col::new("phase", "phase", true, 1),
        Col::new("prs", "PRs", true, 1),
        Col::new("working", "working", true, 2),
        Col::new("waiting", "waiting", true, 3),
        Col::new("stalled", "stalled", true, 4),
        Col::new("reds", "CI reds", true, 3),
        Col::new("ctx", "peak ctx", true, 5),
        Col::new("session", "session", false, 4).capped(30),
    ]
}

/// The day's sessions as a section: every row, or the page of them the shared table's `view` keeps.
pub fn section(rows: &[&BenchSession], view: Option<Summary>) -> Section {
    let count = view.as_ref().map_or(rows.len(), |v| v.total);
    Section {
        id: "sessions",
        head: Some(Head {
            count: Some(count.to_string()),
            ..Head::new("Sessions with a time record", Tone::Plain, None)
        }),
        parts: vec![Part::table(Table {
            pre: "b",
            id: "lb",
            hint: "search, or phase:2/4 state:stalled",
            empty: Some(Shown::note_kept("No sessions.")),
            cols: cols(),
            rows: rows.iter().map(|s| row(s)).collect(),
            view,
            ..Table::default()
        })],
    }
}

fn row(s: &BenchSession) -> ViewRow {
    let fig = |n: Option<f64>, unit: &str| n.map_or("-".into(), |n| format!("{n}{unit}"));
    let tip = |t: &str| (!t.is_empty()).then(|| Shown::note_kept(t));
    let short = s.target.rsplit('/').next().unwrap_or("");
    ViewRow::of(vec![
        Cell {
            tip: tip(s.plan.as_deref().unwrap_or("")),
            ..Cell::new(&s.what())
        },
        Cell::new(s.phase.as_deref().unwrap_or("-")),
        Cell::new(&fig(s.prs_merged, "")),
        Cell::new(&fig(s.working_h, "h")),
        Cell::new(&fig(s.waiting_h, "h")),
        Cell::new(&fig(s.stalled_h, "h")),
        Cell::new(&fig(s.ci_reds, "")),
        Cell::new(&fig(s.peak_k, "k")),
        Cell {
            tip: tip(&s.target),
            ..Cell::tone(short.strip_suffix(":1").unwrap_or(short), Tone::Dim)
        },
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::table::View;
    use serde_json::json;

    fn rec() -> Value {
        json!({"bench": {"sessions": [
            {"target": "lab/dotfiles-agent-1:1", "plan": "/nowhere/quiet-ocean", "phase": "2/4", "prs_merged": 2, "working_h": 1.5, "stalled_h": 0.0, "ci_reds": 0, "cost_usd": 3.0},
            {"target": "lab/dotfiles-agent-2:1", "plan": "/nowhere/loud-river", "phase": "1/1", "prs_merged": 0, "working_h": 0.5, "stalled_h": 0.4, "ci_reds": 2, "cost_usd": 9.5},
            {"target": "lab/notes-agent-3:1", "working_h": 0.2}
        ]}})
    }

    fn what(rows: &[&BenchSession]) -> Vec<String> {
        rows.iter().map(|s| s.what()).collect()
    }

    #[test]
    fn each_session_is_named_by_its_plans_heading_else_its_plans_file_name_and_runs_costliest_first(
    ) {
        let dir = std::env::temp_dir().join(format!("hub-core-bench-names-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let plan = dir.join("ucp-145.md");
        std::fs::write(
            &plan,
            "# ucp-145: first premium sets, Legends and own heroes\n",
        )
        .unwrap();
        let p = plan.to_str().unwrap();
        let ss = sessions(&json!({"bench": {"sessions": [
            {"plan": "/nowhere/quiet-ocean", "cost_usd": 1.0}, {"plan": p, "cost_usd": 5.0}, {"target": "a/b:1"}]}}));
        assert_eq!(
            ss.iter().map(|s| s.name.full()).collect::<Vec<_>>(),
            ["first premium sets", "quiet-ocean", ""]
        );
        assert_eq!(ss[2].what(), "b:1", "no plan: the target's last part");
        assert!(
            sessions(&json!({})).is_empty(),
            "a record with no bench has no sessions"
        );
        let dashed = sessions(&json!({"bench": {"sessions": [
            {"target": "a/b:1", "plan": "-", "phase": "-/-"}]}}));
        assert_eq!(
            (dashed[0].what().as_str(), &dashed[0].phase),
            ("b:1", &None),
            "the record's dashes are no plan and no phase"
        );
        let odd = sessions(&json!({"bench": {"sessions": [
            {"target": "a/b:1", "phase": null, "working_h": "n/a", "plan": 4, "cost_usd": 2.0}, 7]}}));
        assert_eq!(
            odd.len(),
            1,
            "an odd field blanks itself, not the session; a non-object is no session"
        );
        assert_eq!(
            (odd[0].cost_usd, odd[0].working_h, odd[0].phase.clone()),
            (Some(2.0), None, None)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_table_narrows_by_a_chip_a_facet_and_a_bare_word() {
        let ss = sessions(&rec());
        let ask = |q: &str, s: &str| {
            let (rows, t) = View::new::<BenchSession>(q, s, "", "").summary(&ss);
            (what(&rows), t.shown)
        };
        assert_eq!(ask("", "").1, 3);
        assert_eq!(
            ask("", "red").0,
            ["loud-river"],
            "the red chip keeps the session with CI reds"
        );
        assert_eq!(ask("", "merged").0, ["quiet-ocean"]);
        assert_eq!(ask("", "stalled").0, ["loud-river"]);
        assert_eq!(ask("phase:2/4", "").0, ["quiet-ocean"]);
        assert_eq!(
            ask("river", "").0,
            ["loud-river"],
            "a bare word finds the plan's name"
        );
        assert_eq!(ask("notes-agent", "").1, 1, "and the target");
    }

    #[test]
    fn the_section_has_a_cell_for_every_column_and_a_dash_for_a_figure_the_record_lacks() {
        let keys: Vec<&str> = cols().iter().map(|c| c.key).collect();
        assert_eq!(
            keys,
            BenchSession::COLUMNS,
            "no sort key without its column"
        );
        let ss = sessions(&rec());
        let (rows, view) = View::new::<BenchSession>("notes-agent", "", "", "").summary(&ss);
        let s = section(&rows, Some(view));
        assert_eq!(s.head.as_ref().unwrap().count.as_deref(), Some("3"));
        let [Part::Table(t)] = &s.parts[..] else {
            panic!("{s:?}")
        };
        let cells: Vec<&str> = t.rows[0].cells.iter().map(|c| c.value.as_str()).collect();
        let want = [
            "notes-agent-3:1",
            "-",
            "-",
            "0.2h",
            "-",
            "-",
            "-",
            "-",
            "notes-agent-3",
        ];
        assert_eq!(cells, want);
        assert_eq!(cells.len(), keys.len());
    }

    #[test]
    fn a_session_both_stalled_and_red_is_amber_on_both_chips() {
        // The row's hue is asked per chip, so a session under two chips gives each its own.
        let ss = sessions(&rec());
        let s = ss.iter().find(|s| s.in_state("red")).unwrap();
        assert!(s.in_state("stalled"));
        let chips = View::default().states(&ss);
        let tone = |w: &str| chips.iter().find(|c| c.state == w).and_then(|c| c.tone);
        assert_eq!(tone("stalled"), Some(Level::Warn));
        assert_eq!(tone("red"), Some(Level::Warn), "not vocab's red");
        assert_eq!(tone("merged"), None);
    }
}
