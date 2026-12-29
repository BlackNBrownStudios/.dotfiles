//! The `--priority` pass: each open row with no priority tag (and with `--retag <word>` the open
//! rows tagged `#<word>`) gets a priority and its reason from one model call per batch, the
//! boards with the most such rows first, written together by `ptask tag --why`.
//!
//! A row with no id is asked too and written by its raw line, unless that line has a twin in its
//! lane: `ptask --exact` cannot tell twins apart, so the write would fail every night. A started
//! row is only ever raised (ar-4436: a re-judge that turned a high plan phase #low queued the
//! next phase behind every other item). An epic is never asked: `ptask tag` refuses it a tag.
//! A row aimed at a later release (`later`) or held in `## Waiting` (`waiting`) is asked too, so
//! it never surfaces untriaged the day its release opens (ar-6525, ar-11096).
//! `--reasons` adds every open or started row with no `#why/` and keeps the priority it has.

use super::model::{answer_object, jstr};
use super::{by_line, field, grouped, Pass, READ_RC};
use crate::reasons;
use serde_json::Value;
use std::collections::HashMap;

/// The reason of `target` priority closest in kind to `why` (ask 90S7AX: a row keeps its level
/// and takes the closest reason there), else the first listed reason of that priority.
pub(super) fn closest_reason(why: &str, target: &str, list: &[reasons::Reason]) -> Option<String> {
    let why = why.replace('_', "-");
    let kind = match why.as_str() {
        "outage" | "quick-fault" | "red-main" | "runtime-fault" | "firing-alert" | "fault"
        | "minor-fault" => "fault",
        "live-exposure" | "access-hole" => "sec",
        _ => "work",
    };
    let cand = match (kind, target) {
        ("sec", "urgent") => "live-exposure",
        ("sec", "high") => "access-hole",
        ("fault" | "work", "urgent") => "outage",
        ("fault", "high") => "runtime-fault",
        ("work", "high") => "blocks-work",
        ("fault" | "sec", "normal") => "fault",
        ("work", "normal") => "feature",
        ("fault" | "sec", "low") => "minor-fault",
        ("work", "low") => "upkeep",
        _ => "",
    };
    let gives = |slug: &str| {
        list.iter()
            .find(|r| r.slug == slug)
            .map(|r| r.priority.as_str())
    };
    if !cand.is_empty() && gives(cand) == Some(target) {
        return Some(cand.to_string());
    }
    list.iter()
        .find(|r| r.priority == target)
        .map(|r| r.slug.clone())
}

/// Each priority's reasons in list order, `slug, slug`, for the listing.
fn levels(list: &[reasons::Reason]) -> HashMap<&str, String> {
    let mut m: HashMap<&str, Vec<&str>> = HashMap::new();
    for r in list {
        m.entry(r.priority.as_str())
            .or_default()
            .push(r.slug.as_str());
    }
    m.into_iter().map(|(k, v)| (k, v.join(", "))).collect()
}

/// More urgent first: a smaller rank is more urgent. A word off the table ranks as `normal`.
fn rank(word: &str) -> usize {
    agent_core::priority::rank(word)
        .or_else(|| agent_core::priority::rank("normal"))
        .unwrap_or(0)
}

/// What one row of a batch carries into the answer loop.
struct Asked {
    id: String,
    raw: String,
    cur: String,
    cur_why: String,
    open: bool,
}

impl Asked {
    fn of(r: &Value) -> Asked {
        let has_id = r.get("id").is_some_and(|v| !v.is_null());
        let untriaged = r.get("untriaged") == Some(&Value::Bool(true));
        Asked {
            id: if has_id {
                field(r, "id").to_string()
            } else {
                let t: String = field(r, "text").chars().take(40).collect();
                format!(
                    "line {} ({t})",
                    r.get("line").map(|v| v.to_string()).unwrap_or_default()
                )
            },
            raw: if has_id {
                String::new()
            } else {
                field(r, "raw").to_string()
            },
            cur: if untriaged {
                String::new()
            } else {
                field(r, "priority").to_string()
            },
            cur_why: field(r, "prio_why").to_string(),
            open: field(r, "state") == "open",
        }
    }
}

impl Pass {
    /// The rows this pass asks, from the board with `later` and `waiting` read.
    fn priority_rows(&self, board: &Value) -> Vec<Value> {
        let list = |k: &str| {
            board
                .get(k)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        };
        let all: Vec<Value> = [list("rows"), list("later"), list("waiting")].concat();
        let key = |r: &Value| {
            format!(
                "{}\0{}\0{}",
                field(r, "project"),
                field(r, "owner"),
                field(r, "raw")
            )
        };
        let mut twins: HashMap<String, u32> = HashMap::new();
        for r in all
            .iter()
            .filter(|r| r.get("id").is_none_or(Value::is_null))
        {
            *twins.entry(key(r)).or_default() += 1;
        }
        all.into_iter()
            .filter(|r| r.get("id").is_some_and(|v| !v.is_null()) || twins.get(&key(r)) == Some(&1))
            .filter(|r| {
                let state = field(r, "state");
                r.get("owner").is_some_and(|v| !v.is_null())
                    && field(r, "type") != "epic"
                    && (self.only.is_empty() || field(r, "project") == self.only)
                    && ((state == "open"
                        && (r.get("untriaged") == Some(&Value::Bool(true))
                            || (!self.retag.is_empty() && field(r, "priority") == self.retag)))
                        || (self.reasons
                            && (state == "open" || state == "doing")
                            && field(r, "prio_why").is_empty()))
            })
            .collect()
    }

    /// The pass: 0, 1 when a batch failed, or the budget stop.
    pub(super) fn priority_pass(&mut self) -> i32 {
        let Some(board) = self.board(&["--later", "--waiting"]) else {
            return 1;
        };
        let rows = self.priority_rows(&board);
        let mut pairs = grouped(&rows, |r| {
            format!("{}\0{}", field(r, "project"), field(r, "owner"))
        });
        pairs.sort_by_key(|(_, v)| std::cmp::Reverse(v.len()));
        let mut failed = false;
        for (k, v) in pairs {
            let (p, lane) = k.split_once('\0').unwrap_or_default();
            if p.is_empty() {
                continue;
            }
            self.report_item(p);
            let (f, stop) = self.walk(&by_line(v), |s, b| s.priority_batch(p, lane, b, false));
            failed |= f;
            if stop {
                return fleet::EX_TEMPFAIL;
            }
        }
        match (failed, self.budget_stop) {
            (false, true) => fleet::EX_TEMPFAIL,
            (f, _) => i32::from(f),
        }
    }

    /// One call gives each row of `batch` a priority and its reason, and one `ptask tag --why`
    /// writes both. An answer whose priority is not its reason's, or whose reason is not on the
    /// list, writes nothing, except under `--reasons` (see the module doc): there the listing names
    /// the priority a row keeps, an answer with one of its reasons is written at that priority,
    /// and the rows answered with another level's reason or an unknown one are asked once more
    /// on their own (`again`), whose wrong answers are written with that level's closest reason.
    /// Even under `--retag` the human lane's lowering is said, never written.
    fn priority_batch(&mut self, p: &str, lane: &str, batch: &[Value], again: bool) -> i32 {
        let list = match reasons::load() {
            Ok(l) => l,
            Err(e) => {
                self.say(&format!("{e:#}"));
                self.why(&format!("{e:#}"));
                self.failed += 1;
                return READ_RC;
            }
        };
        let rows: Vec<Asked> = batch.iter().map(Asked::of).collect();
        let lv = levels(&list);
        let listing = self.listing(batch, &rows, &lv);
        let label = format!(
            "{p} ({lane}) priority{}",
            if again { ", asked again" } else { "" }
        );
        let answers = match self.ask(
            "priority.md",
            &[("p", p), ("lane", lane), ("listing", &listing)],
            rows.len(),
            &label,
        ) {
            Ok(a) => a,
            Err(rc) => return rc,
        };
        let mut seen = vec![false; rows.len() + 1];
        let mut redo: Vec<usize> = Vec::new();
        for line in &answers {
            let Some((n, v)) = answer_object(line) else {
                continue;
            };
            if n < 1 || n as usize > rows.len() || seen[n as usize] {
                continue; // one answer per row
            }
            seen[n as usize] = true;
            let (prio, why) = (jstr(v.get("priority")), jstr(v.get("why")));
            let a = &rows[n as usize - 1];
            match self.settle(&list, a, (prio, why), (p, lane), again) {
                Settled::Ask => redo.push(n as usize - 1),
                Settled::Skip => {}
                Settled::Write(why) => {
                    let sel: Vec<&str> = if a.raw.is_empty() {
                        vec!["tag", "--why", &why, &a.id]
                    } else {
                        vec!["--exact", "tag", "--why", &why, "--", &a.raw]
                    };
                    if self.pt(p, lane, &sel) {
                        self.tagged += 1;
                    }
                }
            }
        }
        self.kept += seen[1..].iter().filter(|s| !**s).count() as u32;
        if redo.is_empty() {
            return 0;
        }
        // The second ask is smaller than the batch the budget sized, so a cap or a failed answer
        // on it is not the batch's, whose answers are written: its rows wait for the next pass.
        // Only a budget stop carries up, so the walk stops there.
        let again_batch: Vec<Value> = redo.iter().map(|i| batch[*i].clone()).collect();
        match self.priority_batch(p, lane, &again_batch, true) {
            r if r == fleet::EX_TEMPFAIL || r == READ_RC => r,
            _ => 0,
        }
    }

    /// The numbered rows the model reads: `n. [id] text`, each carrying what it keeps.
    fn listing(&self, batch: &[Value], rows: &[Asked], lv: &HashMap<&str, String>) -> String {
        batch
            .iter()
            .zip(rows)
            .enumerate()
            .map(|(i, (r, a))| {
                let id = r.get("id").and_then(Value::as_str).unwrap_or("-");
                let note = if self.reasons && !a.cur.is_empty() && a.cur != self.retag {
                    format!(
                        "(keeps #{}: {}) ",
                        a.cur,
                        lv.get(a.cur.as_str()).map_or("", String::as_str)
                    )
                } else if field(r, "state") == "doing" && a.cur.is_empty() {
                    "(started, never below #normal) ".to_string()
                } else {
                    String::new()
                };
                format!("{}. [{id}] {note}{}", i + 1, field(r, "text"))
                    .chars()
                    .take(300)
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// What one answer comes to: write its reason, skip the row, or ask it again on its own.
    fn settle(
        &mut self,
        list: &[reasons::Reason],
        a: &Asked,
        answer: (String, String),
        at: (&str, &str),
        again: bool,
    ) -> Settled {
        let (mut prio, mut why) = answer;
        let (p, lane) = at;
        let reason_prio = |w: &str| {
            list.iter()
                .find(|r| r.slug == w)
                .map(|r| r.priority.clone())
        };
        let mut want = reason_prio(&why);
        // --reasons adds a reason and keeps the priority a row has, whoever set it, unless --retag names that priority.
        if self.reasons && !a.cur.is_empty() && a.cur != self.retag {
            if want.as_deref() == Some(a.cur.as_str()) {
                prio = a.cur.clone();
            } else if !again {
                return Settled::Ask;
            } else {
                let closest = closest_reason(&why, &a.cur, list);
                let what = if want.is_none() {
                    format!(
                        "answered #why/{}, which is not on the reasons list",
                        if why.is_empty() { "none" } else { &why }
                    )
                } else {
                    format!("would go #{} -> #{prio} (#why/{why})", a.cur)
                };
                let written = closest
                    .as_ref()
                    .map(|c| format!(", written #{} #why/{c}", a.cur))
                    .unwrap_or_default();
                self.say(&format!(
                    "{p} ({lane}): {} {what}: --reasons keeps a row's own priority{written}",
                    a.id
                ));
                want = closest.as_ref().map(|_| a.cur.clone());
                prio = a.cur.clone();
                why = closest.unwrap_or_default();
            }
        }
        if want.as_deref() != Some(prio.as_str()) || want.is_none() {
            return Settled::Skip;
        }
        if prio == a.cur && why == a.cur_why {
            return Settled::Skip;
        }
        if self.reasons && lane == "human" && !a.cur.is_empty() && rank(&prio) > rank(&a.cur) {
            self.say(&format!("{p} (human): {} would go #{} -> #{prio} (#why/{why}): lowering a person's row needs the person", a.id, a.cur));
            return Settled::Skip;
        }
        // An untagged started row ranks as normal, so a low answer would lower it too.
        let floor = if a.cur.is_empty() { "normal" } else { &a.cur };
        if !a.open && rank(&prio) > rank(floor) {
            return Settled::Skip;
        }
        Settled::Write(why)
    }
}

enum Settled {
    Write(String),
    Skip,
    Ask,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn list() -> Vec<reasons::Reason> {
        reasons::load().expect("the repo's reason list")
    }

    fn pass(reasons: bool, retag: &str) -> Pass {
        let mut p = Pass::with_max(&super::super::Args::default(), 10).expect("pass");
        p.reasons = reasons;
        p.retag = retag.to_string();
        p
    }

    #[test]
    fn closest_reason_keeps_the_kind_at_the_target_level() {
        let l = list();
        assert_eq!(
            closest_reason("fault", "high", &l).unwrap(),
            "runtime-fault"
        );
        assert_eq!(
            closest_reason("runtime_fault", "normal", &l).unwrap(),
            "fault"
        );
        assert_eq!(
            closest_reason("runtime-fault", "low", &l).unwrap(),
            "minor-fault"
        );
        assert_eq!(closest_reason("upkeep", "high", &l).unwrap(), "blocks-work");
        assert_eq!(closest_reason("feature", "low", &l).unwrap(), "upkeep");
        assert_eq!(
            closest_reason("access-hole", "urgent", &l).unwrap(),
            "live-exposure"
        );
    }

    #[test]
    fn rows_ask_an_untriaged_later_and_waiting_row_and_skip_epics_twins_and_other_projects() {
        let r = |id: Value, extra: Value| {
            let mut o = json!({"project": "s", "owner": "agent", "type": "fix", "state": "open", "raw": "- [ ] x"});
            o["id"] = id;
            for (k, v) in extra.as_object().unwrap() {
                o[k] = v.clone();
            }
            o
        };
        let board = json!({
            "rows": [r(json!("a"), json!({"untriaged": true})), r(json!("b"), json!({"untriaged": false, "priority": "high"})),
                     r(json!("e"), json!({"untriaged": true, "type": "epic"})), r(json!("o"), json!({"untriaged": true, "project": "t"}))],
            "later": [r(json!("c"), json!({"untriaged": true}))],
            "waiting": [r(json!("d"), json!({"untriaged": true, "state": "open"})), r(json!("f"), json!({"untriaged": false, "priority": "low", "prio_why": ""}))]
        });
        let mut p = pass(false, "");
        p.only = "s".into();
        let ids = |rows: Vec<Value>| {
            rows.iter()
                .map(|r| field(r, "id").to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(p.priority_rows(&board)), ["a", "c", "d"]);
        p.reasons = true;
        assert_eq!(ids(p.priority_rows(&board)), ["a", "b", "c", "d", "f"]);
        p.reasons = false;
        p.retag = "high".into();
        assert_eq!(ids(p.priority_rows(&board)), ["a", "b", "c", "d"]);
        // two id-less rows with one raw line are twins: neither is asked
        let twins = json!({"rows": [r(Value::Null, json!({"untriaged": true})), r(Value::Null, json!({"untriaged": true}))]});
        p.retag.clear();
        assert!(p.priority_rows(&twins).is_empty());
    }

    #[test]
    fn settle_writes_a_matching_answer_and_refuses_a_mismatch_or_an_unknown_reason() {
        let l = list();
        let mut p = pass(false, "");
        let a = Asked {
            id: "s-1".into(),
            raw: String::new(),
            cur: String::new(),
            cur_why: String::new(),
            open: true,
        };
        let w = |p: &mut Pass, prio: &str, why: &str| {
            p.settle(&l, &a, (prio.into(), why.into()), ("s", "agent"), false)
        };
        assert!(matches!(w(&mut p, "normal", "fault"), Settled::Write(s) if s == "fault"));
        assert!(matches!(w(&mut p, "high", "fault"), Settled::Skip));
        assert!(matches!(w(&mut p, "high", "no-such-reason"), Settled::Skip));
    }

    #[test]
    fn settle_never_lowers_a_started_row_and_asks_again_under_reasons() {
        let l = list();
        let started = Asked {
            id: "s-2".into(),
            raw: String::new(),
            cur: String::new(),
            cur_why: String::new(),
            open: false,
        };
        let mut p = pass(false, "");
        assert!(matches!(
            p.settle(
                &l,
                &started,
                ("low".into(), "upkeep".into()),
                ("s", "agent"),
                false
            ),
            Settled::Skip
        ));
        assert!(matches!(
            p.settle(
                &l,
                &started,
                ("high".into(), "requested".into()),
                ("s", "agent"),
                false
            ),
            Settled::Write(_)
        ));
        let keeps = Asked {
            id: "s-3".into(),
            raw: String::new(),
            cur: "high".into(),
            cur_why: String::new(),
            open: true,
        };
        let mut p = pass(true, "");
        // an answer with another level's reason is asked once more, then written at the row's own level
        assert!(matches!(
            p.settle(
                &l,
                &keeps,
                ("normal".into(), "feature".into()),
                ("s", "agent"),
                false
            ),
            Settled::Ask
        ));
        assert!(
            matches!(p.settle(&l, &keeps, ("normal".into(), "feature".into()), ("s", "agent"), true), Settled::Write(s) if s == "blocks-work")
        );
        assert!(
            matches!(p.settle(&l, &keeps, ("high".into(), "requested".into()), ("s", "agent"), false), Settled::Write(s) if s == "requested")
        );
        // the human lane's lowering is said, never written
        let human = Asked {
            id: "s-4".into(),
            raw: String::new(),
            cur: "high".into(),
            cur_why: String::new(),
            open: true,
        };
        let mut p = pass(true, "high");
        assert!(matches!(
            p.settle(
                &l,
                &human,
                ("low".into(), "upkeep".into()),
                ("s", "human"),
                false
            ),
            Settled::Skip
        ));
    }
}
