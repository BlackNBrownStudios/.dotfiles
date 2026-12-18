//! The pipeline snapshot: one row per step between a captured thought and a landed PR, the JSON
//! fleet-bench writes each tick (`pipeline_json`), the same one its `agent_chain_*` gauges come
//! from. `flow` words it as the strip on Home and the line on the Queue tab. A step or number
//! the snapshot lacks is None and never a zero.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use chrono::{Local, TimeZone};

use crate::capacity::clock;
use crate::display::Shown;

/// One reason work stops at a step and how many items or passes it covers, counted by
/// fleet-bench from the step's own record (`why` on a step).
#[derive(Serialize, Deserialize, Debug, PartialEq, Clone, Default)]
pub struct Reason {
    #[serde(deserialize_with = "crate::display::read::note")]
    pub reason: Shown,
    pub n: u64,
}

/// The worst step in one sentence, as fleet-bench words it: a stopped step first, else the
/// largest score past 1. The snapshot owns the choice, so no surface derives its own.
#[derive(Serialize, Deserialize, Debug, PartialEq, Clone, Default)]
pub struct Headline {
    /// The step's registry id.
    #[serde(rename = "step")]
    pub chain_step: String,
    pub verdict: String,
    pub score: Option<f64>,
    /// `dispatch, held 1h04m (106% of 1h): load 18.4. Clears when the machine's load falls.`
    #[serde(deserialize_with = "crate::display::read::note")]
    pub text: Shown,
}

/// One subject that went wrong at a step in the last 24 hours (`notes log --steps`).
#[derive(Serialize, Deserialize, Debug, PartialEq, Clone, Default)]
pub struct Problem {
    pub ts: String,
    /// The row or item it happened to, as the record names it.
    #[serde(rename = "subject")]
    pub target: String,
    pub kind: String,
    /// Empty when the record holds no cause.
    #[serde(deserialize_with = "crate::display::read::note")]
    pub why: Shown,
    pub n: usize,
}

/// One dispatch gate and the work it passed over (`fleet-bench store pipeline-json`, from the chain
/// event log's `skipped` events): how many rows or items it holds now, the oldest of those, and the
/// waits that ended in the last 24 hours.
#[derive(Serialize, Deserialize, Debug, PartialEq, Clone, Default)]
pub struct GateWait {
    pub gate: String,
    pub held: u64,
    pub oldest_min: Option<f64>,
    pub ended_24h: u64,
    pub wait_p50_min: Option<f64>,
    pub wait_p90_min: Option<f64>,
}

/// One board's promotions over 24h.
#[derive(Serialize, Deserialize, Debug, PartialEq, Clone, Default)]
pub struct BoardCount {
    pub project: String,
    pub n: u64,
}

/// One reason the promote stage held or refused rows over 24h, and how many.
#[derive(Serialize, Deserialize, Debug, PartialEq, Clone, Default)]
pub struct PromoteWhy {
    /// `held` or `refused`.
    #[serde(rename = "action")]
    pub state: String,
    #[serde(deserialize_with = "crate::display::read::note")]
    pub why: Shown,
    pub n: u64,
}

/// The promote stage's own events over 24h (`fleet-bench store pipeline-json`, from the chain
/// event log), with the low water that bounds it and the machine that runs it.
#[derive(Serialize, Deserialize, Debug, PartialEq, Clone, Default)]
pub struct PromoteDay {
    pub promoted: u64,
    pub held: u64,
    pub refused: u64,
    /// Minutes since the last promotion; None when none fell in the window.
    pub last_min: Option<f64>,
    /// The boards most promoted from, most first (top 4).
    #[serde(default)]
    pub by_board: Vec<BoardCount>,
    /// The top 3 held and refused reasons.
    #[serde(default)]
    pub why_top: Vec<PromoteWhy>,
    /// `dispatch.LOW_WATER`; None when the setting could not be read.
    pub low_water: Option<u64>,
    /// The queued step's count when the snapshot was taken.
    pub queued: Option<u64>,
    /// The fleet lease holder, the machine that promotes; None when unread.
    #[serde(rename = "holder")]
    pub lease_holder: Option<String>,
}

/// One step (a registry state) or stage of the snapshot, as `pipeline_json` names its fields.
#[derive(Serialize, Deserialize, Debug, PartialEq, Clone, Default)]
pub struct Step {
    /// The state's or stage's registry id: a stage row names it `stage`.
    #[serde(rename = "step", alias = "stage")]
    pub stage: String,
    pub wip: Option<u64>,
    /// The median age of what it holds now, in minutes (the strip's wait).
    pub age_p50_min: Option<f64>,
    pub age_p90_min: Option<f64>,
    pub oldest_min: Option<f64>,
    pub in_24h: Option<u64>,
    pub out_24h: Option<u64>,
    /// Minutes of work the step held in the last 24h, stock times wait (notes-cli `steps`
    /// `work_min_24h`): the Flow head's bottleneck is the in-flight step with the most.
    pub work_min_24h: Option<f64>,
    pub bound: Option<f64>,
    pub ratio: Option<f64>,
    /// What was measured over its bound (`step_age_p90_<step>_max` or the step's own); None with no
    /// bound or no measure, which reads `-` and is never ok.
    pub score: Option<f64>,
    /// `stopped`, `over` (score of 1 or more), `near` (0.8 or more), `ok`, or `-`.
    pub verdict: Option<String>,
    /// The top reasons work stops here, most common first.
    #[serde(default)]
    pub why: Vec<Reason>,
    /// What ends a stop, in the words of the gate that holds (dispatch).
    #[serde(default, deserialize_with = "crate::display::read::next_opt")]
    pub clears: Option<Shown>,
    /// The gate holding the main lane right now, and its gates.tsv id (dispatch).
    #[serde(default, deserialize_with = "crate::display::read::note_opt")]
    pub held: Option<Shown>,
    pub held_kind: Option<String>,
    /// What the score measured and the bound it was taken against: minutes, or rows for promote.
    pub measure: Option<f64>,
    pub measure_bound: Option<f64>,
    pub problems_n: Option<usize>,
    #[serde(default)]
    pub problems: Vec<Problem>,
    /// A stage row's forward moves over 24h (`fleet-bench store pipeline-json`); None when it
    /// could not count.
    #[serde(default)]
    pub moves_24h: Option<u64>,
    /// The dispatch stage's gates, the most held first; None when the chain event log could not be read.
    #[serde(default)]
    pub gates: Option<Vec<GateWait>>,
    /// The promote stage's 24h counts; None when the chain event log could not be read.
    #[serde(default)]
    pub promote_24h: Option<PromoteDay>,
}

#[derive(Serialize, Debug, PartialEq, Clone, Default)]
pub struct Pipeline {
    pub steps: Vec<Step>,
    /// The registry's stages that count one (promote, dispatch), with the same fields as a step.
    pub stages: Vec<Step>,
    /// The worst step and why, as the snapshot words it; None while no step is stopped or over.
    pub headline: Option<Headline>,
    /// When fleet-bench wrote the snapshot (unix seconds). It lags the live queue by up to one
    /// tick, so the surfaces say when it was written.
    pub as_of: Option<i64>,
    /// Each registry loop's moves over 24h by its id; None when the record could not be read, which
    /// the views word as a failed read and never as 0.
    pub loops: Option<BTreeMap<String, u64>>,
    /// Each registry exit's moves over 24h by its id; None as `loops`.
    pub exits: Option<BTreeMap<String, u64>>,
    /// Each item the record holds open, with its minutes per step in 24h (notes-cli `steps`
    /// `lanes`); None when the record could not be read.
    pub lanes: Option<Vec<Lane>>,
}

/// One item the record holds open, and where its time in the last 24h went.
#[derive(Serialize, Deserialize, Debug, PartialEq, Clone, Default)]
pub struct Lane {
    #[serde(rename = "item")]
    pub queue_item: String,
    /// The step it is in now.
    #[serde(rename = "step")]
    pub chain_step: String,
    /// Minutes in that step so far, the whole stay.
    pub here_min: i64,
    /// Minutes in each step inside the last 24h, its current stay included.
    pub min: BTreeMap<String, i64>,
}

/// The summary from the snapshot's text. None when it has no steps: fleet-bench could not build
/// them, which is not the same as an empty pipeline.
pub fn parse(text: &str) -> Result<Option<Pipeline>, String> {
    #[derive(Deserialize)]
    struct Raw {
        as_of: Option<i64>,
        #[serde(default)]
        steps: Vec<Step>,
        #[serde(default)]
        stages: Vec<Step>,
        headline: Option<Headline>,
        loops: Option<BTreeMap<String, u64>>,
        exits: Option<BTreeMap<String, u64>>,
        lanes: Option<Vec<Lane>>,
    }
    let raw: Raw =
        serde_json::from_str(text).map_err(|e| format!("snapshot cannot be read: {e}"))?;
    if raw.steps.is_empty() {
        return Ok(None);
    }
    Ok(Some(Pipeline {
        steps: raw.steps,
        stages: raw.stages,
        headline: raw.headline,
        as_of: raw.as_of,
        loops: raw.loops,
        exits: raw.exits,
        lanes: raw.lanes,
    }))
}

fn read_file(path: &Path) -> Result<Option<Pipeline>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// The snapshot. Ok(None) when fleet-bench has written none.
pub fn read() -> Result<Option<Pipeline>, String> {
    read_file(&crate::boards::pipeline_snapshot())
}

/// When the snapshot `read` reads was last written, or None with none: a reader that keeps what it
/// drew from the snapshot keys it by this.
pub fn written() -> Option<std::time::SystemTime> {
    std::fs::metadata(crate::boards::pipeline_snapshot())
        .and_then(|m| m.modified())
        .ok()
}

/// The stamp: a clock time for today, with the date when the snapshot was last written on an
/// earlier day, so a writer that stopped cannot pass for a fresh reading.
pub(crate) fn stamp(epoch: i64, now: i64) -> String {
    let day = |e| Local.timestamp_opt(e, 0).single().map(|t| t.date_naive());
    match Local.timestamp_opt(epoch, 0).single() {
        Some(t) if day(epoch) != day(now) => t.format("%m-%d %H:%M").to_string(),
        _ => clock(epoch),
    }
}

/// A history cell's time, always with its date (`11-11 00:16`), so today's row reads like the
/// ones beside it from earlier days.
pub(crate) fn dated(epoch: i64) -> String {
    Local
        .timestamp_opt(epoch, 0)
        .single()
        .map_or_else(|| "-".into(), |t| t.format("%m-%d %H:%M").to_string())
}

impl Pipeline {
    /// The step or stage with this registry id.
    pub fn step(&self, name: &str) -> Option<&Step> {
        self.steps
            .iter()
            .chain(&self.stages)
            .find(|s| s.stage == name)
    }

    /// The headline as one line, `Bottleneck: needs you, age p90 9h (137% of 4h): ...`, with the
    /// step in the surface's words (`name`) where the snapshot has the record's.
    pub fn headline_line(&self, name: impl Fn(&str) -> String) -> Option<String> {
        let h = self.headline.as_ref()?;
        let text = h.text.full();
        Some(match text.strip_prefix(&format!("{}, ", h.chain_step)) {
            Some(rest) => format!("Bottleneck: {}, {rest}", name(&h.chain_step)),
            None => format!("Bottleneck: {text}"),
        })
    }

    /// When the snapshot was written, if known; a date is added from an earlier day.
    pub fn as_of_label(&self) -> Option<String> {
        self.as_of.map(|t| stamp(t, Local::now().timestamp()))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A snapshot as `pipeline_json` writes it, one `(step, wip, age p90, ratio)` per row: the
    /// score is the ratio, the verdict follows it, and the headline is the step furthest over. A
    /// fixture-registry stage id (promote, dispatch) is a stage row.
    pub(crate) fn snapshot(rows: &[(&str, u64, f64, f64)]) -> Pipeline {
        let is_stage = |id: &str| {
            agent_core::stages::fixture()
                .arrows
                .iter()
                .any(|g| g.id == id)
        };
        let (stages, steps): (Vec<_>, Vec<_>) = rows
            .iter()
            .map(|(step, wip, p90, ratio)| {
                let verdict = match *ratio {
                    r if r >= 1.0 => "over",
                    r if r >= 0.8 => "near",
                    _ => "ok",
                };
                let key = if is_stage(step) { "stage" } else { "step" };
                serde_json::json!({key: step, "wip": wip, "age_p90_min": p90,
                    "bound": p90 / ratio, "ratio": ratio, "score": ratio, "verdict": verdict,
                    "problems_n": null, "gates": []})
            })
            .partition(|r| r.get("stage").is_some());
        let dur = |m: f64| agent_core::fmt::dur_min(Some(m.round() as i64));
        let worst = rows
            .iter()
            .filter(|r| r.3 >= 1.0)
            .max_by(|a, b| a.3.total_cmp(&b.3));
        let headline = worst.map(|(step, _, p90, ratio)| {
            serde_json::json!({"step": step, "verdict": "over", "score": ratio,
                "text": format!("{step}, age p90 {} ({}% of {}).", dur(*p90),
                    (ratio * 100.0).round(), dur(p90 / ratio))})
        });
        let text = serde_json::json!({"as_of": null, "steps": steps, "stages": stages, "headline": headline});
        parse(&text.to_string()).unwrap().unwrap()
    }

    #[test]
    fn the_headline_is_the_snapshots_and_words_its_step_as_the_surface_does() {
        let p = snapshot(&[("waiting", 2, 540.0, 2.25), ("queued", 3, 60.0, 0.5)]);
        assert_eq!(
            p.headline_line(str::to_string).unwrap(),
            "Bottleneck: waiting, age p90 9h00m (225% of 4h00m)."
        );
        assert_eq!(
            p.headline_line(|s| format!("<{s}>")).unwrap(),
            "Bottleneck: <waiting>, age p90 9h00m (225% of 4h00m)."
        );
    }

    #[test]
    fn the_snapshots_choice_stands_and_no_headline_is_none() {
        let p = snapshot(&[("queued", 3, 90.0, 1.5), ("waiting", 2, 540.0, 3.0)]);
        assert_eq!(p.headline.unwrap().chain_step, "waiting");
        let p = snapshot(&[("waiting", 2, 90.0, 0.9), ("running", 1, 60.0, 0.5)]);
        assert_eq!(p.headline_line(str::to_string), None);
        // The reader derives nothing: a snapshot whose steps are over but names no headline has none.
        let p = parse(r#"{"steps": [{"step": "queued", "score": 3.0, "verdict": "over"}]}"#)
            .unwrap()
            .unwrap();
        assert_eq!(p.headline, None);
    }

    #[test]
    fn a_stage_row_carries_its_score_reasons_and_what_clears_its_stop() {
        let p = parse(
            r#"{"as_of": 7, "steps": [{"step": "queued", "wip": 3}],
                "stages": [{"stage": "dispatch", "from": "queued", "to": "running", "wip": 21, "score": 1.06, "verdict": "stopped",
                "measure": 64, "measure_bound": 60, "held": "pace target: 41 live", "held_kind": "pace",
                "clears": "Clears when a session ends", "why": [{"reason": "held by pace", "n": 14}],
                "problems_n": 1,
                "problems": [{"ts": "t", "subject": "a", "kind": "failed", "why": "", "n": 2}]}]}"#,
        )
        .unwrap()
        .unwrap();
        // The stage is found by its id among the stages, never as a step.
        assert_eq!((p.steps.len(), p.stages.len()), (1, 1));
        let d = p.step("dispatch").unwrap();
        assert_eq!(
            (p.as_of, d.verdict.as_deref(), d.score, d.problems[0].n),
            (Some(7), Some("stopped"), Some(1.06), 2)
        );
        assert_eq!(
            (
                d.held_kind.as_deref(),
                d.clears.as_ref().map(Shown::full),
                d.why[0].n
            ),
            (Some("pace"), Some("Clears when a session ends"), 14)
        );
        assert_eq!(p.step("running"), None);
        // A step from before the fields existed reads None and no reasons, never ok.
        let old = parse(r#"{"steps": [{"step": "queued", "wip": 2}]}"#)
            .unwrap()
            .unwrap();
        let q = old.step("queued").unwrap();
        assert_eq!(
            (q.score, q.verdict.as_deref(), q.why.len()),
            (None, None, 0)
        );
    }

    #[test]
    fn the_stamp_says_when_the_snapshot_was_written() {
        let mut p = snapshot(&[("queued", 3, 60.0, 0.5)]);
        assert_eq!(p.as_of_label(), None, "unknown age adds nothing");
        let t = Local::now().timestamp() - 60;
        p.as_of = Some(t);
        // A minute ago is yesterday in the first minute of a day, so the label may carry the date
        // (CI, 2026-12-08 00:00:05Z); the day rule is checked on a fixed clock below.
        let label = p.as_of_label().unwrap();
        assert!(label.ends_with(&clock(t)), "{label}");
    }

    #[test]
    fn a_stamp_from_an_earlier_day_carries_its_date() {
        let now = 1_794_010_893;
        assert_eq!(stamp(now - 60, now), clock(now - 60));
        let old = stamp(now - 3 * 86_400, now);
        assert_eq!(old.len(), "11-04 12:40".len(), "{old}");
        // A history cell carries the date even for today.
        assert_eq!(dated(now - 60).len(), "11-04 12:40".len());
        assert!(dated(now - 60).ends_with(&clock(now - 60)));
    }

    #[test]
    fn negative_control_no_file_no_steps_and_a_bad_file_are_not_an_empty_pipeline() {
        let dir = std::env::temp_dir().join(format!("hub-pipeline-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("pipeline.json");
        assert_eq!(read_file(&f), Ok(None), "not written yet");
        assert_eq!(
            parse(r#"{"steps": []}"#),
            Ok(None),
            "fleet-bench could not build it"
        );
        std::fs::write(&f, "{half").unwrap();
        assert!(read_file(&f).unwrap_err().contains("cannot be read"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
