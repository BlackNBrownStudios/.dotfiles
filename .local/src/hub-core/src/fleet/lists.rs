//! The lists on one runner's page (`#sessions/runners/<name>`) as shared tables: its activity, its
//! calls, a judge's per-rule eval and the answer judge's cells. Its runs are `Job` rows
//! (`jobs::Job`'s table) and an intake runner's intake steps are `outbox::Step` rows. agent-web serves each under its own view keys (its `RUNNER_TABLES`).

use super::{Call, Cell, Outcome, Score};
use crate::table::{Row, Sum, Val};

/// A count as a sortable number.
fn num(n: impl Into<f64>) -> Val {
    Val::Num(n.into())
}

/// Live or not, as the cell says it.
fn yes(b: bool) -> Val {
    Val::word(if b { "yes" } else { "no" })
}

/// The live and off chips of a judge's eval row.
fn live_chip(live: bool, state: &str) -> bool {
    match state {
        "live" => live,
        "off" => !live,
        _ => false,
    }
}

/// One line of the runner's activity log: its outcome word and what it said.
impl Row for Outcome {
    const COLUMNS: &'static [&'static str] = &["when", "outcome", "text"];
    const STATES: &'static [&'static str] = &["all", "passed", "failed", "blocked"];
    const FACETS: &'static [&'static str] = &["outcome"];
    const KEY: &'static [&'static str] = &["when", "text"];
    const HIDE_EMPTY: bool = true;
    const LEAD: &'static str = "text";
    const GLANCE: &'static [&'static str] = &["when", "outcome"];
    const STATUS: &'static str = "outcome";

    fn val(&self, col: &str) -> Val {
        match col {
            "when" => self.at.map_or(Val::None, |t| Val::Num(t as f64)),
            "outcome" => Val::word(&self.verdict),
            "text" => Val::word(self.text.full()),
            _ => Val::None,
        }
    }

    fn in_state(&self, state: &str) -> bool {
        match state {
            "passed" => self.ok == Some(true),
            "failed" => self.ok == Some(false),
            "blocked" => self.ok.is_none(),
            _ => false,
        }
    }
}

/// One model call the runner made, newest first, with its Langfuse trace when there is one.
impl Row for Call {
    const COLUMNS: &'static [&'static str] =
        &["when", "took", "model", "cost", "tokens", "ok", "trace"];
    const STATES: &'static [&'static str] = &["all", "ok", "error"];
    const FACETS: &'static [&'static str] = &["model"];
    const KEY: &'static [&'static str] = &["when", "trace"];
    const SUMS: &'static [(&'static str, Sum)] = &[
        ("took", Sum::Ms),
        ("cost", Sum::Usd),
        ("tokens", Sum::Tokens),
    ];
    const HIDE_EMPTY: bool = true;
    const LEAD: &'static str = "when";
    const GLANCE: &'static [&'static str] = &["cost", "ok", "trace"];
    const STATUS: &'static str = "ok";

    fn val(&self, col: &str) -> Val {
        match col {
            "when" => Val::Num(self.at as f64),
            "took" => Val::Num(self.ms as f64),
            "model" => Val::word(&self.model),
            "cost" => self.cost.into(),
            "tokens" => Val::Num(self.tokens as f64),
            "ok" => Val::word(if self.ok { "ok" } else { "error" }),
            "trace" => Val::word(&self.id),
            _ => Val::None,
        }
    }

    fn in_state(&self, state: &str) -> bool {
        match state {
            "ok" => self.ok,
            "error" => !self.ok,
            _ => false,
        }
    }
}

/// One rule of a judge's eval under its current prompt, judge-eval's numbers as it gives them.
impl Row for Score {
    const COLUMNS: &'static [&'static str] = &[
        "rule",
        "calls",
        "scored",
        "precision",
        "false_defer",
        "live",
    ];
    const STATES: &'static [&'static str] = &["all", "live", "off"];
    const FACETS: &'static [&'static str] = &[];
    const KEY: &'static [&'static str] = &["rule"];
    const SUMS: &'static [(&'static str, Sum)] = &[("calls", Sum::Count), ("scored", Sum::Count)];
    const HIDE_EMPTY: bool = true;
    const LEAD: &'static str = "rule";
    const GLANCE: &'static [&'static str] = &["precision", "false_defer", "live"];

    fn val(&self, col: &str) -> Val {
        match col {
            "rule" => Val::word(&self.judge_rule),
            "calls" => num(self.verdicts),
            "scored" => num(self.scored),
            "precision" => self.precision.into(),
            "false_defer" => self.false_defer_pct.into(),
            "live" => yes(self.live),
            _ => Val::None,
        }
    }

    fn in_state(&self, state: &str) -> bool {
        live_chip(self.live, state)
    }
}

/// The answer judge per type and impact level, judge-eval's cell under its current prompt.
impl Row for Cell {
    const COLUMNS: &'static [&'static str] = &[
        "type",
        "level",
        "verdicts",
        "scored",
        "precision",
        "pending",
        "live",
        "audited",
        "raised",
    ];
    const STATES: &'static [&'static str] = &["all", "live", "off"];
    const FACETS: &'static [&'static str] = &["type", "level"];
    const KEY: &'static [&'static str] = &["type", "level"];
    const SUMS: &'static [(&'static str, Sum)] = &[
        ("verdicts", Sum::Count),
        ("scored", Sum::Count),
        ("pending", Sum::Count),
    ];
    const HIDE_EMPTY: bool = true;
    const LEAD: &'static str = "type";
    const GLANCE: &'static [&'static str] = &["level", "precision", "live"];
    const STATUS: &'static str = "level";

    fn val(&self, col: &str) -> Val {
        match col {
            "type" => Val::word(&self.kind),
            "level" => Val::word(&self.level),
            "verdicts" => num(self.verdicts),
            "scored" => num(self.scored),
            "precision" => self.precision.into(),
            "pending" => num(self.pending),
            "live" => yes(self.live),
            "audited" => num(self.audited),
            "raised" => self.level_raised_pct.into(),
            _ => Val::None,
        }
    }

    fn in_state(&self, state: &str) -> bool {
        live_chip(self.live, state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::table::View;

    fn shown<R: Row>(rows: &[R], q: &str, state: &str) -> usize {
        View::new::<R>(q, state, "", "").apply(rows).len()
    }

    fn outcome(word: &str, ok: Option<bool>, text: &str) -> Outcome {
        Outcome {
            verdict: word.into(),
            ok,
            at: Some(1),
            text: crate::display::Shown::note(text),
        }
    }

    #[test]
    fn activity_filters_by_outcome_chip_and_word() {
        let r = [
            outcome("WORKED", Some(true), "moved 3 from the outbox"),
            outcome("FAILED", Some(false), "gh timed out"),
            outcome("BLOCKED", None, "held by budget"),
        ];
        assert_eq!(shown(&r, "outcome:FAILED", ""), 1);
        assert_eq!(shown(&r, "", "passed"), 1);
        assert_eq!(shown(&r, "", "blocked"), 1);
        assert_eq!(shown(&r, "outbox", ""), 1);
    }

    fn call(model: &str, ok: bool, id: &str) -> Call {
        Call {
            id: id.into(),
            at: 1,
            ms: 900,
            ok,
            model: model.into(),
            cost: Some(0.5),
            tokens: 100,
            link: String::new(),
        }
    }

    #[test]
    fn calls_filter_by_model_chip_and_word() {
        let r = [
            call("claude-opus-5-5", true, "fac1"),
            call("claude-haiku-5-5", false, "fac2"),
            call("claude-haiku-5-5", true, "bee3"),
        ];
        assert_eq!(shown(&r, "model:claude-opus-5-5", ""), 1);
        assert_eq!(shown(&r, "", "error"), 1);
        assert_eq!(shown(&r, "", "ok"), 2);
        assert_eq!(shown(&r, "bee3", ""), 1);
    }

    fn score(rule: &str, live: bool) -> Score {
        Score {
            judge_rule: rule.into(),
            verdicts: 4,
            scored: 2,
            precision: Some(80.0),
            live,
            ..Default::default()
        }
    }

    #[test]
    fn eval_rules_filter_by_live_chip_and_word() {
        let r = [
            score("scope", true),
            score("agent_policy", false),
            score("credential_or_account", false),
        ];
        assert_eq!(shown(&r, "", "live"), 1);
        assert_eq!(shown(&r, "", "off"), 2);
        assert_eq!(shown(&r, "rule:scope", ""), 1);
        assert_eq!(shown(&r, "policy", ""), 1);
    }

    fn cell(kind: &str, level: &str, live: bool) -> Cell {
        Cell {
            kind: kind.into(),
            level: level.into(),
            live,
            ..Default::default()
        }
    }

    #[test]
    fn cells_filter_by_type_level_chip_and_word() {
        let r = [
            cell("scope", "self", true),
            cell("scope", "fleet", false),
            cell("agent_policy", "repo", false),
        ];
        assert_eq!(shown(&r, "type:scope", ""), 2);
        assert_eq!(shown(&r, "level:fleet", ""), 1);
        assert_eq!(shown(&r, "", "live"), 1);
        assert_eq!(shown(&r, "policy", ""), 1);
    }
}
