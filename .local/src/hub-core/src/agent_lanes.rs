//! Sessions > Lanes: one row per harness and model with its real work, for both surfaces
//! (dashboards rule 8). `lanes.rs` is the release Timeline's swimlanes; these are the agent lanes.
//!
//! | Column | Source |
//! |---|---|
//! | items, landed, redo, $/PR | `fleet-bench models --json`, parsed and summed by `costs` (`parse_models`, `summed`) |
//!
//! fleet-bench scores the work; this module only lays it out by lane, so a lane's numbers equal
//! the Costs tab's model cut. A models row is one lane, under its run type's first harness.
//! Nothing the read lacks is shown as 0: it is `-`.
//!
//! The command takes seconds, so the machine that renders a surface runs it at most once per
//! `Kept::KEEP_SECS` for every surface on it (a file under `~/.cache/hub`); a failed read is never kept.

use serde::{Deserialize, Serialize};

use crate::costs::{self, Eval};
use crate::display::Shown;
use crate::links::{Kind, Link};
use crate::session_actions::Runner;
use crate::table::{Row, Sum, Val};
use fleet_tools::text::dash;

/// One lane: a harness and model, with what its real work says.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Lane {
    pub harness: String,
    /// Empty for the harness's default model.
    pub model: String,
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

fn num(v: Option<u64>) -> String {
    v.map_or_else(|| "-".into(), |n| n.to_string())
}

impl Lane {
    /// The lane's name as one word, `codex/sol`, the scorecard's spelling.
    pub fn name(&self) -> String {
        let model = if self.model.is_empty() {
            "default"
        } else {
            &self.model
        };
        format!("{}/{model}", self.harness)
    }

    /// A column as both surfaces draw it: `-` for what the read lacks, never 0.
    pub fn cell(&self, col: &str) -> String {
        match col {
            "harness" => self.harness.clone(),
            "model" => dash(&self.model).into(),
            "items" => num(self.items),
            "landed" => self
                .landed
                .map_or_else(|| "-".into(), crate::jobpods::percent),
            "redo" => num(self.redo),
            "per_pr" => agent_core::fmt::usd_opt(self.per_pr),
            _ => String::new(),
        }
    }

    /// The real-work columns from the models row of this lane.
    fn work(&mut self, e: &Eval) {
        let Some(s) = costs::summed(&[e]) else {
            return;
        };
        // A lane with no done items has no real work to show, whatever its redo count.
        if s.done == 0 {
            return;
        }
        self.items = Some(s.done);
        self.harnesses = e.harnesses.clone();
        self.landed = s.landed;
        self.redo = Some(s.redo);
        self.per_pr = s.per_pr;
    }
}

impl Row for Lane {
    const COLUMNS: &'static [&'static str] =
        &["harness", "model", "items", "landed", "redo", "per_pr"];
    const STATES: &'static [&'static str] = &["all", "work"];
    const FACETS: &'static [&'static str] = &["harness"];
    const KEY: &'static [&'static str] = &["harness", "model"];
    const SUMS: &'static [(&'static str, Sum)] = &[
        ("items", Sum::Count),
        ("landed", Sum::Count),
        ("redo", Sum::Count),
    ];
    const LEAD: &'static str = "model";
    const GLANCE: &'static [&'static str] = &["harness", "landed"];
    const LEGEND: &'static [(&'static str, &'static str)] =
        &[("work", "has done queue items in fleet-bench's window")];

    fn val(&self, col: &str) -> Val {
        let n = |v: Option<u64>| Val::from(v.map(|n| n as f64));
        match col {
            "harness" => Val::word(&self.harness),
            "model" => Val::word(&self.model),
            "items" => n(self.items),
            "landed" => Val::from(self.landed),
            "redo" => n(self.redo),
            "per_pr" => Val::from(self.per_pr),
            _ => Val::None,
        }
    }

    fn in_state(&self, state: &str) -> bool {
        match state {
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

/// The read laid out by lane, or why there is none.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Lanes {
    /// When the read ran, unix seconds.
    pub at: i64,
    /// `<source>: <why>` when the read failed.
    #[serde(deserialize_with = "crate::display::read::notes")]
    pub errors: Vec<Shown>,
    /// fleet-bench's window for the real-work columns, in days.
    pub work_days: Option<u32>,
    /// By harness and model.
    pub rows: Vec<Lane>,
}

/// One lane per models row. `unrecorded` is an item with no outcomes row, not a model: it is no lane.
fn lanes_of(evals: &[Eval]) -> Vec<Lane> {
    let mut rows: Vec<Lane> = evals
        .iter()
        .filter(|e| e.model != "unrecorded")
        .map(|e| {
            let mut l = Lane {
                harness: e.harnesses.first().unwrap_or(&e.run_type).clone(),
                model: e.model.clone(),
                ..Lane::default()
            };
            l.work(e);
            l
        })
        .collect();
    rows.sort_by(|a, b| (&a.harness, &a.model).cmp(&(&b.harness, &b.model)));
    rows
}

/// Run the models command and lay it out by lane. A failed read is named in `errors`.
pub fn gather(runner: &dyn Runner, now: i64) -> Lanes {
    let mut errors = vec![];
    let (evals, work_days) = runner
        .run(&crate::session_actions::argv(&costs::MODELS_ARGV))
        .and_then(|out| costs::parse_models(&out))
        .unwrap_or_else(|e| {
            errors.push(Shown::note(&format!("fleet-bench models: {e}")));
            (vec![], None)
        });
    Lanes {
        at: now,
        errors,
        work_days,
        rows: lanes_of(&evals),
    }
}

/// Kept for `KEEP_SECS` only when the read answered; `kept::read::<Lanes>()` reads it.
impl crate::kept::Kept for Lanes {
    const FILE: &'static str = "agent-lanes.json";
    /// How long one read serves every reader on this machine.
    const KEEP_SECS: i64 = 300; // mechanism: fleet-bench's window is days; a lane moves no faster than its items land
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
