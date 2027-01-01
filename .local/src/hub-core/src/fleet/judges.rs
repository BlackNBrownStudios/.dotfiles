//! The judges part: `judge-eval --all --json` in process, the one scorer
//! (`~/.local/src/docs/judges.md`): the answer judge's tiles and each judge's per-rule table.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::Paths;
use crate::display::{read, Shown};
use crate::table::{Row, Summary, Val, View};

/// A lane's score over a window as judge-eval counts and words it (its `score_7d`), never
/// model-written: the cell text and the title that says what it counted.
#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
#[serde(default)]
pub struct RunnerScore {
    /// "93% untouched", "n<30" under the bar, "-" for a lane with no counted outcome.
    #[serde(deserialize_with = "read::chip")]
    pub text: Shown,
    /// "7d, 41 of 44 right, 3 pending, triage-untouched".
    #[serde(deserialize_with = "crate::display::read::note")]
    pub title: crate::display::Shown,
}

/// One judge lane from judge-eval, under its current prompt.
#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
pub struct Eval {
    pub prompt_sha: String,
    /// The rules judge-eval runs live for the lane.
    #[serde(default, rename = "live")]
    pub live_rules: Vec<String>,
    pub total: Score,
    #[serde(default)]
    pub rules: Vec<Score>,
}

/// judge-eval's numbers for one rule (or the lane's total), as it gives them.
#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
pub struct Score {
    #[serde(default, rename = "rule")]
    pub judge_rule: String,
    #[serde(default)]
    pub verdicts: u32,
    #[serde(default)]
    pub errors: u32,
    #[serde(default)]
    pub scored: u32,
    pub precision: Option<f64>,
    pub false_defer_pct: Option<f64>,
    #[serde(default)]
    pub live: bool,
}

#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Judge {
    /// Answered, and the human's answer (or the review of a live answer) matched.
    pub agree: u32,
    pub disagree: u32,
    /// The judge said this one is the human's ("asks-you").
    pub deferred: u32,
    /// Judged, still waiting on the human.
    pub pending: u32,
    /// Answered in the session as free text naming no option, which no call can match.
    pub unscored: u32,
    /// agree / (agree + disagree) in percent, and Cohen's kappa; null with nothing scored.
    pub precision: Option<f64>,
    pub kappa: Option<f64>,
    /// The judge prompt the counts are under (its git blob, short).
    #[serde(rename = "prompt")]
    pub prompt_sha: String,
    /// The last 7 days under any prompt, what a reader asks first.
    pub week: JudgeWeek,
    /// Every verdict, newest first and under any prompt, as judge-eval lists them; after
    /// [`Judge::view`], the ones a surface lists.
    pub verdicts: Vec<AskVerdict>,
    /// One per type and impact level under the current prompt, as judge-eval scores them.
    pub cells: Vec<Cell>,
    /// The verdicts' table controls, counted over every verdict: set by [`Judge::view`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table: Option<Summary>,
}

impl Judge {
    /// Page `page` of `per` of the verdicts `view` keeps, with the summary over all of them.
    pub fn view(&mut self, view: &View, page: usize, per: usize) {
        let all = std::mem::take(&mut self.verdicts);
        let (mut shown, mut table) = view.summary(&all);
        crate::table::page(&mut shown, &mut table, page, per);
        self.verdicts = shown.into_iter().cloned().collect();
        self.table = Some(table);
    }
}

/// judge-eval's numbers for one type at one impact level (self, repo, fleet): what a
/// promotion is weighed on. A live cell scores only the answers the human reviewed (`audited`).
#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
#[serde(default)]
pub struct Cell {
    /// Empty for a verdict that recorded no type or no level.
    #[serde(rename = "type")]
    pub kind: String,
    pub level: String,
    pub verdicts: u32,
    pub scored: u32,
    pub pending: u32,
    /// In percent, with its Wilson 95% interval; null with nothing scored.
    pub precision: Option<f64>,
    pub precision_lo: Option<f64>,
    pub precision_hi: Option<f64>,
    pub live: bool,
    pub audited: u32,
    /// The share of its verdicts a Fleet floor raised above the judge's own rating.
    pub level_raised_pct: Option<f64>,
}

#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
#[serde(default)]
pub struct JudgeWeek {
    /// Asks the judge really answered, in percent of its verdicts.
    pub live_pct: Option<f64>,
    /// Asks it answered or would answer.
    pub coverage: Option<f64>,
    pub precision: Option<f64>,
}

/// The answer judge's filters on its verdict list, the first showing them all: its state tiles.
pub const ASK_FILTERS: [&str; 5] = ["all", "answered", "would answer", "passed", "wrong"];

#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
#[serde(default)]
pub struct AskVerdict {
    pub id: String,
    pub project: String,
    #[serde(deserialize_with = "read::note")]
    pub question: Shown,
    /// The class of the question, on verdicts that record one.
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(rename = "rule")]
    pub judge_rule: String,
    /// answered, would answer, passed or error.
    #[serde(rename = "said")]
    pub state: String,
    /// The option it answered or would answer.
    #[serde(deserialize_with = "read::note")]
    pub judge: Shown,
    #[serde(deserialize_with = "read::note")]
    pub reason: Shown,
    /// The quote from the ask behind the call.
    #[serde(deserialize_with = "read::note")]
    pub evidence: Shown,
    /// What the human did: their answer, kept, or pending.
    #[serde(deserialize_with = "read::note")]
    pub you: Shown,
    /// right, wrong, needless (a pass where the human took the recommendation), pending or -.
    pub score: String,
    pub at: Option<i64>,
}

impl AskVerdict {
    /// Whether this row is under one of `ASK_FILTERS`.
    pub fn shown(&self, filter: &str) -> bool {
        match filter {
            "all" => true,
            "wrong" => self.score == "wrong",
            said => self.state == said,
        }
    }

    /// The Type cell: the ask's kind, else the rule the judge read it under.
    pub fn ask_type(&self) -> &str {
        if self.kind.is_empty() {
            &self.judge_rule
        } else {
            &self.kind
        }
    }
}

impl Row for AskVerdict {
    const COLUMNS: &'static [&'static str] =
        &["when", "project", "type", "said", "question", "why", "you"];
    const STATES: &'static [&'static str] = &ASK_FILTERS;
    const FACETS: &'static [&'static str] = &[];
    const KEY: &'static [&'static str] = &["when", "question"];
    const LEAD: &'static str = "question";
    const GLANCE: &'static [&'static str] = &["said", "why", "you"];
    const STATUS: &'static str = "said";
    const LEGEND: &'static [(&'static str, &'static str)] = &[
        ("answered", "the judge answered the ask"),
        ("would answer", "it would have answered, had it been live"),
        ("passed", "it left the ask to you"),
        ("wrong", "your answer was not the judge's"),
    ];

    fn val(&self, col: &str) -> Val {
        let text = |s: &str| Val::Text(s.to_string());
        match col {
            "when" => self.at.map_or(Val::None, |t| Val::Num(t as f64)),
            "project" => text(&self.project),
            "type" => text(self.ask_type()),
            "said" => text(&self.state),
            "question" => text(self.question.full()),
            "why" => Val::Text(
                [
                    self.judge_rule.as_str(),
                    self.evidence.full(),
                    self.reason.full(),
                ]
                .join(" "),
            ),
            "you" => text(self.you.full()),
            _ => Val::None,
        }
    }

    fn in_state(&self, state: &str) -> bool {
        self.shown(state)
    }

    fn tone(&self, chip: &str) -> Option<crate::vocab::Level> {
        (chip == "wrong").then_some(crate::vocab::Level::Bad)
    }
}

/// `judge-eval --all --json` in process over the confs this reader reads, so both see the same
/// lanes: the slow part (seconds), which agent-web keeps and hands to `files_with` and
/// `runner::read_with`, so only the files are read per request.
pub fn judge_eval(paths: &Paths) -> Result<String, String> {
    fleet_tools::judge_eval::cli::report_json(&paths.agents)
}

/// `judge-eval prompts <lane>` in process over the confs this reader reads, about 0.3 s (measured
/// at load 28, 2026-11-23): the lane's full instruction set, and each problem it met (a PROMPT file
/// it cannot read). The text it could read still shows beside them.
pub fn judge_prompts(paths: &Paths, lane: &str) -> (String, Vec<String>) {
    fleet_tools::judge_eval::cli::prompts_page(&paths.agents, lane)
}

/// The answer judge's tiles, each lane's per-rule table and each lane's score, by agent name.
pub type Judges = (Judge, HashMap<String, Eval>, HashMap<String, RunnerScore>);

/// From one `judge-eval --all --json`, under each judge's current prompt: the answer judge's
/// tiles and each lane's per-rule table; under any prompt, each lane's 7d score. No count is made
/// here: judge-eval is the one scorer.
pub fn judges(json: &str) -> Result<Judges, String> {
    #[derive(Deserialize)]
    struct All {
        agents: Vec<Agent>,
    }
    #[derive(Deserialize)]
    struct Agent {
        agent: String,
        prompt_sha: String,
        total: Total,
        #[serde(default)]
        week: JudgeWeek,
        #[serde(default)]
        verdicts: Vec<AskVerdict>,
        #[serde(default)]
        cells: Vec<Cell>,
        #[serde(default)]
        live: Vec<String>,
        #[serde(default)]
        rules: Vec<Score>,
        #[serde(default)]
        score_7d: Option<RunnerScore>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct Total {
        // precision is read through `score`: a field named here would hide it from the flatten.
        #[serde(flatten)]
        score: Score,
        tp: u32,
        fp: u32,
        deferred: u32,
        pending: u32,
        unscorable: u32,
        kappa: Option<f64>,
    }
    let all: All = serde_json::from_str(json).map_err(|e| format!("judge-eval: {e}"))?;
    let mut evals = HashMap::new();
    let mut scores = HashMap::new();
    let mut ask = None;
    for mut a in all.agents {
        if let Some(sc) = a.score_7d.take() {
            scores.insert(a.agent.clone(), sc);
        }
        evals.insert(
            a.agent.clone(),
            Eval {
                prompt_sha: a.prompt_sha.chars().take(7).collect(),
                live_rules: a.live.clone(),
                total: a.total.score.clone(),
                rules: a.rules.clone(),
            },
        );
        if a.agent == "ask-judge" {
            ask = Some(a);
        }
    }
    let a = ask.ok_or("judge-eval: no ask-judge block")?;
    let t = a.total;
    let judge = Judge {
        agree: t.tp,
        disagree: t.fp,
        deferred: t.deferred,
        pending: t.pending,
        unscored: t.unscorable,
        precision: t.score.precision,
        kappa: t.kappa,
        prompt_sha: a.prompt_sha.chars().take(7).collect(),
        week: a.week,
        verdicts: a.verdicts,
        cells: a.cells,
        table: None,
    };
    Ok((judge, evals, scores))
}
