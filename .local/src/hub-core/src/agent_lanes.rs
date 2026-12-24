//! Sessions > Lanes: one row per harness and model, its canary grade beside its real work, for
//! both surfaces (dashboards rule 8). `lanes.rs` is the release Timeline's swimlanes; these are
//! the agent lanes.
//!
//! | Column | Source |
//! |---|---|
//! | runs, pass (with its Wilson interval), claude, vs claude, min/run | `fleet-bench canary list --by harness,model --json`, one row per harness, model, effort and context (a context other than full) |
//! | items, landed, redo, $/PR | `fleet-bench models --json`, parsed and summed by `costs` (`parse_models`, `evals_of`, `summed`) |
//!
//! fleet-bench scores both; this module only joins them, so a lane's numbers equal the scorecard's
//! Canary lanes section and the Costs tab's model cut. The join is costs' own: a models row joins a
//! canary lane when its run type takes the lane's harness and it names the lane's model. The models
//! rows carry no effort or context, so every effort and context of one model shows the same real
//! work. A models row no canary lane joined is a lane of its own, under its run type's first
//! harness, with no canary columns. Nothing either source lacks is shown as 0: it is `-`.
//!
//! Both commands take seconds, so the machine that renders a surface runs them at most once per
//! `Kept::KEEP_SECS` for every surface on it (a file under `~/.cache/hub`); a failed read is never kept.

use serde::{Deserialize, Serialize};

use crate::costs::{self, Eval};
use crate::display::Shown;
use crate::links::{Kind, Link};
use crate::session_actions::Runner;
use crate::table::{Row, Val};

/// The canary command: one JSON object a line, one line per harness, model, effort and context.
pub const CANARY_ARGV: [&str; 6] = [
    "fleet-bench",
    "canary",
    "list",
    "--by",
    "harness,model",
    "--json",
];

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
    context: Option<String>,
    runs: u64,
    pass_rate: Option<f64>,
    pass_ci: Option<Ci>,
    claude_pass_rate_same: Option<f64>,
    vs_claude: Option<String>,
    min_per_run: Option<f64>,
}

/// One lane: a harness, model, effort and context, with what its canaries and its real work say.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Lane {
    pub harness: String,
    /// Empty for the harness's default model.
    pub model: String,
    /// Empty for the lane's default effort, and on a lane with no canary runs.
    pub effort: String,
    /// The canary's context condition other than full (`minimal`); empty for full and real work.
    #[serde(default)]
    pub context: String,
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
    /// The harnesses whose work `items` counts: fleet-bench adds up a run type's harnesses
    /// (claude and claude-lazer). Empty when `items` is None.
    #[serde(default)]
    pub harnesses: Vec<String>,
    /// Landed over rated items, 0..1.
    pub landed: Option<f64>,
    pub redo: Option<u64>,
    /// Dollars per landed PR.
    pub per_pr: Option<f64>,
}

fn pct(v: Option<f64>) -> String {
    v.map_or_else(|| "-".into(), crate::jobpods::percent)
}

fn num(v: Option<u64>) -> String {
    v.map_or_else(|| "-".into(), |n| n.to_string())
}

fn dash(s: &str) -> String {
    if s.is_empty() {
        "-".into()
    } else {
        s.to_string()
    }
}

impl Lane {
    /// The lane's name as one word, `codex/sol@high#minimal`, the scorecard's spelling.
    pub fn name(&self) -> String {
        let model = if self.model.is_empty() {
            "default"
        } else {
            &self.model
        };
        let tag = |mark: &str, v: &str| {
            if v.is_empty() {
                String::new()
            } else {
                format!("{mark}{v}")
            }
        };
        format!(
            "{}/{model}{}{}",
            self.harness,
            tag("@", &self.effort),
            tag("#", &self.context)
        )
    }

    /// A column as both surfaces draw it: `-` for what neither source has, never 0.
    pub fn cell(&self, col: &str) -> String {
        match col {
            "harness" => self.harness.clone(),
            "model" => dash(&self.model),
            "effort" => dash(&self.effort),
            "context" => dash(&self.context),
            "runs" => num(self.runs),
            "pass" => match (self.pass, self.pass_ci) {
                (Some(p), Some(c)) => format!(
                    "{} ({:.0}-{:.0})",
                    crate::jobpods::percent(p),
                    c.lo * 100.0,
                    c.hi * 100.0
                ),
                (p, _) => pct(p),
            },
            "claude" => pct(self.claude),
            "vs_claude" => dash(&self.vs_claude),
            "min_run" => self
                .min_per_run
                .map_or_else(|| "-".into(), |m| format!("{m:.1}")),
            "items" => num(self.items),
            "landed" => pct(self.landed),
            "redo" => num(self.redo),
            "per_pr" => agent_core::fmt::usd_opt(self.per_pr),
            _ => String::new(),
        }
    }

    /// The real-work columns from the models rows that join this lane.
    fn work(&mut self, evals: &[&Eval]) {
        let Some(s) = costs::summed(evals) else {
            return;
        };
        // A lane with no done items has no real work to show, whatever its redo count.
        if s.done == 0 {
            return;
        }
        self.items = Some(s.done);
        for h in evals.iter().flat_map(|e| &e.harnesses) {
            if !self.harnesses.contains(h) {
                self.harnesses.push(h.clone());
            }
        }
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
        "context",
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
            "context" => Val::word(&self.context),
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

    /// The model opens the lane's sessions. Both terms are exact, so `claude` is not
    /// `claude-lazer`, and the model is by its fleet-bench key, which is what a session row
    /// carries: `claude-opus-5-5` finds `opus`. A lane on its harness's default model names no
    /// model, so it opens every session of the harness. The harnesses its real work also ran on
    /// are asked for too (a repeated key is any of them), so the list holds what `items` counts.
    fn link(&self, col: &str) -> Option<Link> {
        if col != Self::LEAD {
            return None;
        }
        let mut q = format!("harness:={}", self.harness);
        for h in self.harnesses.iter().filter(|h| **h != self.harness) {
            q.push_str(&format!(" harness:={h}"));
        }
        if !self.model.is_empty() {
            q.push_str(&format!(" model:={}", costs::alias(&self.model)));
        }
        Some(Link::to(Kind::SessionsView, q))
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
    /// By harness, model, effort and context.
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
    let mut rows: Vec<Lane> = canary
        .into_iter()
        .map(|c| {
            let model = c.model.unwrap_or_default();
            let mine = costs::evals_of(evals, &c.harness, &costs::alias(&model), &model);
            let mut l = Lane {
                harness: c.harness,
                model,
                effort: c.effort.unwrap_or_default(),
                context: c.context.unwrap_or_default(),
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
    let alone: Vec<&Eval> = evals
        .iter()
        .filter(|e| {
            e.model != "unrecorded"
                && !rows
                    .iter()
                    .any(|l| costs::joins(e, &l.harness, &costs::alias(&l.model), &l.model))
        })
        .collect();
    for e in alone {
        let mut l = Lane {
            harness: e.harnesses.first().unwrap_or(&e.run_type).clone(),
            model: e.model.clone(),
            ..Lane::default()
        };
        l.work(&[e]);
        rows.push(l);
    }
    rows.sort_by(|a, b| {
        (&a.harness, &a.model, &a.effort, &a.context)
            .cmp(&(&b.harness, &b.model, &b.effort, &b.context))
    });
    rows
}

/// Run both commands and join them. A source that fails is named in `errors`.
pub fn gather(runner: &dyn Runner, now: i64) -> Lanes {
    let argv = crate::session_actions::argv;
    let mut errors = vec![];
    let canary = runner
        .run(&argv(&CANARY_ARGV))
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

/// Kept for `KEEP_SECS` only when both sources answered; `kept::read::<Lanes>()` reads it.
impl crate::kept::Kept for Lanes {
    const FILE: &'static str = "agent-lanes.json";
    /// How long one read serves every reader on this machine.
    const KEEP_SECS: i64 = 300; // mechanism: fleet-bench's windows are days; a lane moves no faster than its canary runs
    fn fresh(runner: &dyn Runner, now: i64) -> Self {
        gather(runner, now)
    }
    fn at(&self) -> i64 {
        self.at
    }
    fn whole(&self) -> bool {
        self.errors.is_empty()
    }
}

#[cfg(test)]
mod tests;
