//! Sessions > Lanes: one row per harness and model, its canary grade beside its real work, for
//! both surfaces (dashboards rule 8). `lanes.rs` is the release Timeline's swimlanes; these are
//! the agent lanes.
//!
//! | Column | Source |
//! |---|---|
//! | runs, pass (with its Wilson interval), claude, vs claude, min/run | `fleet-bench canary list --by harness,model --json`, one row per harness, model and effort |
//! | items, landed, redo, $/PR | `fleet-bench models --json`, parsed and summed by `costs` (`parse_models`, `evals_of`, `summed`) |
//!
//! fleet-bench scores both; this module only joins them, so a lane's numbers equal the scorecard's
//! Canary lanes section and the Costs tab's model cut. The join is costs' own: a models row joins a
//! canary lane when its run type takes the lane's harness and it names the lane's model. The models
//! rows carry no effort, so every effort of one model shows the same real work. A models row no
//! canary lane joined is a lane of its own, under its run type's first harness, with no canary
//! columns. Nothing either source lacks is shown as 0: it is `-`.
//!
//! Both commands take seconds, so the machine that renders a surface runs them at most once per
//! `KEEP_SECS` for every surface on it (a file under `~/.cache/hub`); a failed read is never kept.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::costs::{self, Eval};
use crate::display::Shown;
use crate::session_actions::Runner;
use crate::table::{Row, Val};

/// How long one read serves every reader on this machine.
pub const KEEP_SECS: i64 = 300; // mechanism: fleet-bench's windows are days; a lane moves no faster than its canary runs

/// The canary command: one JSON object a line, one line per harness, model and effort.
pub const CANARY_ARGV: [&str; 5] = ["fleet-bench", "canary", "list", "--by", "harness,model"];

/// A Wilson interval, 0..1.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Default)]
pub struct Ci {
    pub lo: f64,
    pub hi: f64,
}

/// One `canary list --by harness,model --json` line: the fields this tab shows.
#[derive(Deserialize, Debug, Clone, PartialEq, Default)]
#[serde(default)]
struct Canary {
    harness: String,
    model: Option<String>,
    effort: Option<String>,
    runs: u64,
    pass_rate: Option<f64>,
    pass_ci: Option<Ci>,
    claude_pass_rate_same: Option<f64>,
    vs_claude: Option<String>,
    min_per_run: Option<f64>,
}

/// One lane: a harness, model and effort, with what its canaries and its real work say.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Lane {
    pub harness: String,
    /// Empty for the harness's default model.
    pub model: String,
    /// Empty for the lane's default effort, and on a lane with no canary runs.
    pub effort: String,
    /// Canary runs graded; None for a lane only real work knows.
    pub runs: Option<u64>,
    /// Canary pass rate, 0..1, and its interval.
    pub pass: Option<f64>,
    pub pass_ci: Option<Ci>,
    /// claude's pass rate on the same canary tasks.
    pub claude: Option<f64>,
    /// `above`, `below` or `overlap` (the two intervals), empty when there is no claude baseline.
    pub vs_claude: String,
    /// Minutes a canary run took.
    pub min_per_run: Option<f64>,
    /// Real work: done queue items; None when the models read has none for this lane.
    pub items: Option<u64>,
    /// Landed over rated items, 0..1.
    pub landed: Option<f64>,
    pub redo: Option<u64>,
    /// Dollars per landed PR.
    pub per_pr: Option<f64>,
}

fn pct(v: Option<f64>) -> String {
    v.map_or_else(|| "-".into(), |v| format!("{:.0}%", v * 100.0))
}

fn dash(s: &str) -> String {
    if s.is_empty() {
        "-".into()
    } else {
        s.to_string()
    }
}

impl Lane {
    /// The lane's name as one word, `codex/sol@high`, the scorecard's spelling.
    pub fn name(&self) -> String {
        let model = if self.model.is_empty() {
            "default"
        } else {
            &self.model
        };
        match self.effort.as_str() {
            "" => format!("{}/{model}", self.harness),
            e => format!("{}/{model}@{e}", self.harness),
        }
    }

    /// A column as both surfaces draw it: `-` for what neither source has, never 0.
    pub fn cell(&self, col: &str) -> String {
        match col {
            "harness" => self.harness.clone(),
            "model" => dash(&self.model),
            "effort" => dash(&self.effort),
            "runs" => self.runs.map_or_else(|| "-".into(), |n| n.to_string()),
            "pass" => match (self.pass, self.pass_ci) {
                (Some(p), Some(c)) => {
                    format!("{} ({:.0}-{:.0})", pct(Some(p)), c.lo * 100.0, c.hi * 100.0)
                }
                (p, _) => pct(p),
            },
            "claude" => pct(self.claude),
            "vs_claude" => dash(&self.vs_claude),
            "min_run" => self
                .min_per_run
                .map_or_else(|| "-".into(), |m| format!("{m:.1}")),
            "items" => self.items.map_or_else(|| "-".into(), |n| n.to_string()),
            "landed" => pct(self.landed),
            "redo" => self.redo.map_or_else(|| "-".into(), |n| n.to_string()),
            "per_pr" => self
                .per_pr
                .map_or_else(|| "-".into(), |d| format!("${d:.2}")),
            _ => String::new(),
        }
    }

    /// The real-work columns from the models rows that join this lane.
    fn work(&mut self, evals: &[&Eval]) {
        let Some(s) = costs::summed(evals) else {
            return;
        };
        // A lane with no done items has no real work to show, whatever its redo count.
        self.items = (s.done > 0).then_some(s.done);
        self.landed = s.landed;
        self.redo = Some(s.redo);
        self.per_pr = s.per_pr;
    }
}

impl Row for Lane {
    const COLUMNS: &'static [&'static str] = &[
        "harness",
        "model",
        "effort",
        "runs",
        "pass",
        "claude",
        "vs_claude",
        "min_run",
        "items",
        "landed",
        "redo",
        "per_pr",
    ];
    const STATES: &'static [&'static str] = &["all", "below", "canary", "work"];
    const FACETS: &'static [&'static str] = &["harness", "vs_claude"];
    const LEAD: &'static str = "model";
    const GLANCE: &'static [&'static str] = &["harness", "pass", "landed"];
    const LEGEND: &'static [(&'static str, &'static str)] = &[
        (
            "below",
            "its canary pass interval is under claude's on the same tasks",
        ),
        ("canary", "graded by canary runs"),
        ("work", "has done queue items in fleet-bench's window"),
    ];
    const TONES: &'static [(&'static str, crate::vocab::Level)] =
        &[("below", crate::vocab::Level::Bad)];

    fn val(&self, col: &str) -> Val {
        let n = |v: Option<u64>| Val::from(v.map(|n| n as f64));
        match col {
            "harness" => Val::word(&self.harness),
            "model" => Val::word(&self.model),
            "effort" => Val::word(&self.effort),
            "vs_claude" => Val::word(&self.vs_claude),
            "runs" => n(self.runs),
            "pass" => Val::from(self.pass),
            "claude" => Val::from(self.claude),
            "min_run" => Val::from(self.min_per_run),
            "items" => n(self.items),
            "landed" => Val::from(self.landed),
            "redo" => n(self.redo),
            "per_pr" => Val::from(self.per_pr),
            _ => Val::None,
        }
    }

    fn in_state(&self, state: &str) -> bool {
        match state {
            "below" => self.vs_claude == "below",
            "canary" => self.runs.is_some(),
            "work" => self.items.is_some(),
            _ => true,
        }
    }
}

/// Both reads joined, or why there are none.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Lanes {
    /// When the read ran, unix seconds.
    pub at: i64,
    /// `<source>: <why>` for each source that could not be read; the other's rows still show.
    #[serde(deserialize_with = "crate::display::read::notes")]
    pub errors: Vec<Shown>,
    /// fleet-bench's window for the real-work columns, in days.
    pub work_days: Option<u32>,
    /// By harness, model and effort.
    pub rows: Vec<Lane>,
}

fn parse_canary(out: &str) -> Result<Vec<Canary>, String> {
    out.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str::<Canary>(l).map_err(|e| e.to_string()))
        .collect()
}

/// The canary lanes with the models rows joined, then each models row no lane joined. `canary`
/// or `evals` may be empty (a failed read): the other's rows still show.
fn join(canary: Vec<Canary>, evals: &[Eval]) -> Vec<Lane> {
    let mut joined = vec![false; evals.len()];
    let mut rows: Vec<Lane> = canary
        .into_iter()
        .map(|c| {
            let model = c.model.unwrap_or_default();
            let mine = costs::evals_of(evals, &c.harness, &costs::alias(&model), &model);
            for e in &mine {
                if let Some(i) = evals.iter().position(|x| std::ptr::eq(x, *e)) {
                    joined[i] = true;
                }
            }
            let mut l = Lane {
                harness: c.harness,
                model,
                effort: c.effort.unwrap_or_default(),
                runs: Some(c.runs),
                pass: c.pass_rate,
                pass_ci: c.pass_ci,
                claude: c.claude_pass_rate_same,
                vs_claude: c.vs_claude.unwrap_or_default(),
                min_per_run: c.min_per_run,
                ..Lane::default()
            };
            l.work(&mine);
            l
        })
        .collect();
    // `unrecorded` is an item with no outcomes row, not a model: it is no lane.
    for (e, _) in evals
        .iter()
        .zip(&joined)
        .filter(|(e, j)| !**j && e.model != "unrecorded")
    {
        let mut l = Lane {
            harness: e.harnesses.first().unwrap_or(&e.run_type).clone(),
            model: e.model.clone(),
            ..Lane::default()
        };
        l.work(&[e]);
        rows.push(l);
    }
    rows.sort_by(|a, b| (&a.harness, &a.model, &a.effort).cmp(&(&b.harness, &b.model, &b.effort)));
    rows
}

/// Run both commands and join them. A source that fails is named in `errors`.
pub fn gather(runner: &dyn Runner, now: i64) -> Lanes {
    let argv = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let mut errors = vec![];
    let mut canary_argv = argv(&CANARY_ARGV);
    canary_argv.push("--json".into());
    let canary = runner
        .run(&canary_argv)
        .and_then(|out| parse_canary(&out))
        .unwrap_or_else(|e| {
            errors.push(Shown::note(&format!("fleet-bench canary list: {e}")));
            vec![]
        });
    let (evals, work_days) = runner
        .run(&argv(&costs::MODELS_ARGV))
        .and_then(|out| costs::parse_models(&out))
        .unwrap_or_else(|e| {
            errors.push(Shown::note(&format!("fleet-bench models: {e}")));
            (vec![], None)
        });
    Lanes {
        at: now,
        errors,
        work_days,
        rows: join(canary, &evals),
    }
}

/// Where this machine keeps the last read: hub's cache dir.
pub fn cache_path() -> PathBuf {
    crate::jobs::Paths::from_env()
        .cache
        .join("agent-lanes.json")
}

/// Kept for `KEEP_SECS` only when both sources answered.
impl crate::kept::Kept for Lanes {
    fn at(&self) -> i64 {
        self.at
    }
    fn whole(&self) -> bool {
        self.errors.is_empty()
    }
}

/// The read kept at `path` while it is younger than `KEEP_SECS`, else a fresh one, kept there
/// when both sources answered (`kept::read_or`).
pub fn read_with(runner: &dyn Runner, path: &Path, now: i64) -> Lanes {
    crate::kept::read_or(path, now, KEEP_SECS, || gather(runner, now))
}

/// This machine's lanes: the kept read, or both commands run now.
pub fn read() -> Lanes {
    read_with(
        &crate::session_actions::System,
        &cache_path(),
        crate::jobs::now(),
    )
}

#[cfg(test)]
mod tests;
