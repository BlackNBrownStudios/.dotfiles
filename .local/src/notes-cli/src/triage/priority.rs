//! The `--priority` pass: each open row with no priority tag (and with `--retag <word>` the open
//! rows tagged `#<word>`) gets a priority and its reason from one model call per batch, the
//! boards with the most such rows first, written together by `ptask tag --why`.
//!
//! A row with no id is asked too and written by its raw line, unless that line has a twin in its
//! lane: `ptask --exact` cannot tell twins apart, so the write would fail every night. A started
//! row is only ever raised (a re-judge that turned a high plan phase #low queued the
//! next phase behind every other item). An epic is never asked: `ptask tag` refuses it a tag.
//! A row aimed at a later release (`later`) or held in `## Waiting` (`waiting`) is asked too, so
//! it never surfaces untriaged the day its release opens.
//! `--reasons` adds every open or started row with no `#why/` and keeps the priority it has.

use super::model::{answered, jstr, numbered};
use super::{by_line, field, grouped, Pass};
use crate::reasons;
use serde_json::Value;
use std::collections::HashMap;

/// The reason of `target` priority closest in kind to `why` (a row keeps its level and takes
/// the closest reason there), else the first listed reason of that priority.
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
    if list.iter().any(|r| r.slug == cand && r.priority == target) {
        return Some(cand.to_string());
    }
    list.iter()
        .find(|r| r.priority == target)
        .map(|r| r.slug.clone())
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
        let has_id = !r.get("id").is_none_or(Value::is_null);
        let text: String = field(r, "text").chars().take(40).collect();
        let (id, raw) = match has_id {
            true => (field(r, "id").to_string(), String::new()),
            false => (
                format!("line {} ({text})", r["line"]),
                field(r, "raw").to_string(),
            ),
        };
        let triaged = r.get("untriaged") != Some(&Value::Bool(true));
        Asked {
            id,
            raw,
            cur: if triaged { field(r, "priority") } else { "" }.to_string(),
            cur_why: field(r, "prio_why").to_string(),
            open: field(r, "state") == "open",
        }
    }
}

impl Pass {
    /// The rows this pass asks, from the board with `later` and `waiting` read.
    fn priority_rows(&self, board: &Value) -> Vec<Value> {
        let all: Vec<&Value> = ["rows", "later", "waiting"]
            .iter()
            .flat_map(|k| board[k].as_array().into_iter().flatten())
            .collect();
        let no_id = |r: &Value| r.get("id").is_none_or(Value::is_null);
        let key = |r: &Value| ["project", "owner", "raw"].map(|k| field(r, k).to_string());
        let mut twins: HashMap<_, u32> = HashMap::new();
        for r in all.iter().filter(|r| no_id(r)) {
            *twins.entry(key(r)).or_default() += 1;
        }
        let want = |r: &Value| {
            let (state, prio) = (field(r, "state"), field(r, "priority"));
            let untriaged = r.get("untriaged") == Some(&Value::Bool(true));
            (state == "open" && (untriaged || (!self.retag.is_empty() && prio == self.retag)))
                || (self.reasons
                    && (state == "open" || state == "doing")
                    && field(r, "prio_why").is_empty())
        };
        all.into_iter()
            .filter(|r| {
                (!no_id(r) || twins[&key(r)] == 1) && r.get("owner").is_some_and(|v| !v.is_null())
            })
            .filter(|r| {
                !agent_core::rows::is_epic(Some(field(r, "type")))
                    && (self.only.is_empty() || field(r, "project") == self.only)
                    && want(r)
            })
            .cloned()
            .collect()
    }

    /// The pass: 0, 1 when a batch failed, or the budget stop.
    pub(super) fn priority_pass(&mut self) -> i32 {
        let Some(board) = self.board(&["--later", "--waiting"]) else {
            return 1;
        };
        let list = match reasons::load() {
            Ok(l) => l,
            Err(e) => {
                self.fail(&format!("{e:#}"));
                self.failed += 1;
                return 1;
            }
        };
        let rows = self.priority_rows(&board);
        let key = |r: &Value| ["project", "owner"].map(|k| field(r, k)).join("\0");
        let mut pairs = grouped(&rows, key);
        pairs.sort_by_key(|(_, v)| std::cmp::Reverse(v.len()));
        let mut failed = false;
        for (k, v) in pairs {
            let (p, lane) = k.split_once('\0').unwrap_or_default();
            if p.is_empty() {
                continue;
            }
            self.report_item(p);
            let (f, stop) = self.walk(&by_line(v), |s, b| {
                s.priority_batch(p, lane, b, false, &list)
            });
            failed |= f;
            if stop {
                return self.verdict(failed);
            }
        }
        self.verdict(failed)
    }

    /// One call gives each row of `batch` a priority and its reason, and one `ptask tag --why`
    /// writes both. An answer whose priority is not its reason's, or whose reason is not on the
    /// list, writes nothing, except under `--reasons` (see the module doc): there the listing names
    /// the priority a row keeps, an answer with one of its reasons is written at that priority,
    /// and the rows answered with another level's reason or an unknown one are asked once more
    /// on their own (`again`), whose wrong answers are written with that level's closest reason.
    /// Even under `--retag` the human lane's lowering is said, never written.
    fn priority_batch(
        &mut self,
        p: &str,
        lane: &str,
        batch: &[Value],
        again: bool,
        list: &[reasons::Reason],
    ) -> Result<(), i32> {
        let rows: Vec<Asked> = batch.iter().map(Asked::of).collect();
        let listing = self.listing(batch, &rows, list);
        let label = format!(
            "{p} ({lane}) priority{}",
            if again { ", asked again" } else { "" }
        );
        let vars = [("p", p), ("lane", lane), ("listing", listing.as_str())];
        let answers = self.ask("priority.md", &vars, rows.len(), &label)?;
        let mut redo: Vec<usize> = Vec::new();
        let given = answered(&answers, rows.len());
        self.kept += (rows.len() - given.len()) as u32;
        for (i, v) in given {
            let (prio, why) = (jstr(v.get("priority")), jstr(v.get("why")));
            let a = &rows[i];
            match self.settle(list, a, (prio, why), (p, lane), again) {
                Settled::Ask => redo.push(i),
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
        if redo.is_empty() {
            return Ok(());
        }
        // The second ask is smaller than the batch the budget sized, so a cap or a failed answer
        // on it is not the batch's, whose answers are written: its rows wait for the next pass.
        // Only a budget stop carries up, so the walk stops there.
        let again_batch: Vec<Value> = redo.iter().map(|i| batch[*i].clone()).collect();
        match self.priority_batch(p, lane, &again_batch, true, list) {
            Err(r) if r == fleet_base::EX_TEMPFAIL => Err(r),
            _ => Ok(()),
        }
    }

    /// The numbered rows the model reads: `n. [id] text`, each carrying what it keeps.
    fn listing(&self, batch: &[Value], rows: &[Asked], list: &[reasons::Reason]) -> String {
        let line = |i: usize, (r, a): (&Value, &Asked)| {
            let id = r.get("id").and_then(Value::as_str).unwrap_or("-");
            let note = if self.reasons && !a.cur.is_empty() && a.cur != self.retag {
                let slugs: Vec<&str> = list
                    .iter()
                    .filter(|x| x.priority == a.cur)
                    .map(|x| x.slug.as_str())
                    .collect();
                format!("(keeps #{}: {}) ", a.cur, slugs.join(", "))
            } else if field(r, "state") == "doing" && a.cur.is_empty() {
                "(started, never below #normal) ".to_string()
            } else {
                String::new()
            };
            numbered(i, id, &note, field(r, "text"))
        };
        let lines: Vec<String> = (batch.iter().zip(rows))
            .enumerate()
            .map(|(i, p)| line(i, p))
            .collect();
        lines.join("\n")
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
        let mut want = list
            .iter()
            .find(|r| r.slug == why)
            .map(|r| r.priority.clone());
        // --reasons adds a reason and keeps the priority a row has, whoever set it, unless --retag names that priority.
        if self.reasons && !a.cur.is_empty() && a.cur != self.retag {
            if want.as_deref() == Some(a.cur.as_str()) {
                prio = a.cur.clone();
            } else if !again {
                return Settled::Ask;
            } else {
                let closest = closest_reason(&why, &a.cur, list);
                let what = match want {
                    None => format!(
                        "answered #why/{}, which is not on the reasons list",
                        if why.is_empty() { "none" } else { &why }
                    ),
                    Some(_) => format!("would go #{} -> #{prio} (#why/{why})", a.cur),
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
        if want.as_deref() != Some(prio.as_str()) || (prio == a.cur && why == a.cur_why) {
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
mod steps;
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

    fn asked(id: &str, cur: &str, open: bool) -> Asked {
        let (id, cur) = (id.to_string(), cur.to_string());
        Asked {
            id,
            raw: String::new(),
            cur,
            cur_why: String::new(),
            open,
        }
    }

    /// `settle` for project `s` on `lane`, the answer (priority, reason).
    fn settled(p: &mut Pass, a: &Asked, ans: (&str, &str), lane: &str, again: bool) -> Settled {
        p.settle(&list(), a, (ans.0.into(), ans.1.into()), ("s", lane), again)
    }

    #[test]
    fn settle_never_lowers_a_started_row() {
        let started = asked("s-2", "", false);
        let mut p = pass(false, "");
        assert!(matches!(
            settled(&mut p, &started, ("low", "upkeep"), "agent", false),
            Settled::Skip
        ));
        assert!(matches!(
            settled(&mut p, &started, ("high", "requested"), "agent", false),
            Settled::Write(_)
        ));
    }

    #[test]
    fn settle_asks_again_under_reasons_then_keeps_the_rows_level() {
        let keeps = asked("s-3", "high", true);
        let mut p = pass(true, "");
        // an answer with another level's reason is asked once more, then written at the row's own level
        assert!(matches!(
            settled(&mut p, &keeps, ("normal", "feature"), "agent", false),
            Settled::Ask
        ));
        let again = settled(&mut p, &keeps, ("normal", "feature"), "agent", true);
        assert!(matches!(again, Settled::Write(s) if s == "blocks-work"));
        let own = settled(&mut p, &keeps, ("high", "requested"), "agent", false);
        assert!(matches!(own, Settled::Write(s) if s == "requested"));
    }

    #[test]
    fn settle_says_the_human_lanes_lowering_and_never_writes_it() {
        let human = asked("s-4", "high", true);
        let mut p = pass(true, "high");
        assert!(matches!(
            settled(&mut p, &human, ("low", "upkeep"), "human", false),
            Settled::Skip
        ));
    }

    #[test]
    fn closest_reason_crosses_kinds_only_where_a_level_has_none_of_its_own() {
        let l = list();
        for (why, target, want) in [
            ("outage", "normal", "fault"),
            ("live-exposure", "high", "access-hole"),
            ("live-exposure", "normal", "fault"),
            ("live-exposure", "low", "minor-fault"),
            ("fault", "urgent", "outage"),
            ("feature", "urgent", "outage"),
            ("upkeep", "normal", "feature"),
        ] {
            let got = closest_reason(why, target, &l);
            assert_eq!(got.as_deref(), Some(want), "{why} at {target}");
        }
        assert_eq!(closest_reason("fault", "someday", &l), None);
        // a list without the closest reason gives the first of that level
        let without: Vec<_> = list().into_iter().filter(|r| r.slug != "fault").collect();
        let first = without.iter().find(|r| r.priority == "normal").unwrap();
        let got = closest_reason("outage", "normal", &without);
        assert_eq!(got.as_ref(), Some(&first.slug));
    }

    #[test]
    fn a_row_is_asked_by_its_id_else_by_its_line() {
        let a = Asked::of(
            &json!({"id": "s-1", "raw": "- [ ] x", "state": "open", "priority": "high", "prio_why": "requested"}),
        );
        assert_eq!((a.id.as_str(), a.raw.as_str()), ("s-1", ""));
        assert_eq!((a.cur.as_str(), a.cur_why.as_str()), ("high", "requested"));
        assert!(a.open);
        // the board gives an untriaged row a default priority: it is none the row was given
        let b = Asked::of(
            &json!({"id": null, "line": 7, "text": "y".repeat(50), "raw": "- [ ] y",
                                  "state": "doing", "priority": "normal", "untriaged": true}),
        );
        assert_eq!(b.id, format!("line 7 ({})", "y".repeat(40)));
        assert_eq!((b.raw.as_str(), b.cur.as_str()), ("- [ ] y", ""));
        assert!(!b.open);
    }

    #[test]
    fn the_listing_says_what_a_row_keeps() {
        let batch = [
            json!({"id": "s-1", "text": "a", "state": "open", "priority": "urgent"}),
            json!({"id": "s-2", "text": "b", "state": "doing"}),
            json!({"text": "c", "state": "open"}),
        ];
        let rows: Vec<Asked> = batch.iter().map(Asked::of).collect();
        let l = list();
        let shown = |p: &Pass| p.listing(&batch, &rows, &l);
        let bare = "1. [s-1] a\n2. [s-2] (started, never below #normal) b\n3. [-] c";
        assert_eq!(shown(&pass(false, "")), bare);
        let urgent: Vec<&str> = l
            .iter()
            .filter(|r| r.priority == "urgent")
            .map(|r| r.slug.as_str())
            .collect();
        let keeps = format!("1. [s-1] (keeps #urgent: {}) a", urgent.join(", "));
        assert_eq!(shown(&pass(true, "")).lines().next(), Some(keeps.as_str()));
        // the level being re-judged is not kept
        assert_eq!(shown(&pass(true, "urgent")), bare);
    }

    #[test]
    fn a_row_moves_up_and_an_open_agent_row_moves_down() {
        let mut p = pass(true, "high");
        let mut wrote = |a: &Asked, ans: (&str, &str), lane: &str| matches!(settled(&mut p, a, ans, lane, false), Settled::Write(w) if w == ans.1);
        let open = asked("s-5", "high", true);
        assert!(wrote(&open, ("urgent", "outage"), "human"));
        assert!(wrote(&open, ("high", "requested"), "human")); // its level kept, a reason added
        assert!(wrote(&open, ("low", "upkeep"), "agent"));
        let started = asked("s-6", "high", false);
        assert!(!wrote(&started, ("low", "upkeep"), "agent"));
        assert!(wrote(&started, ("urgent", "outage"), "agent"));
        // an untagged started row counts as normal
        let untagged = asked("s-7", "", false);
        assert!(wrote(&untagged, ("normal", "feature"), "agent"));
    }

    #[test]
    fn settle_writes_nothing_a_row_already_says() {
        let mut p = pass(false, "high");
        let mut a = asked("s-8", "high", true);
        a.cur_why = "requested".into();
        let mut got = |ans| settled(&mut p, &a, ans, "agent", false);
        assert!(matches!(got(("high", "requested")), Settled::Skip));
        assert!(matches!(got(("high", "red-main")), Settled::Write(w) if w == "red-main"));
    }

    #[test]
    fn a_reason_off_the_list_twice_becomes_the_closest_at_the_rows_level() {
        let mut p = pass(true, "");
        let keeps = asked("s-9", "high", true);
        let first = settled(&mut p, &keeps, ("high", "because"), "agent", false);
        assert!(matches!(first, Settled::Ask));
        let again = settled(&mut p, &keeps, ("high", "because"), "agent", true);
        assert!(matches!(again, Settled::Write(w) if w == "blocks-work"));
    }
}
