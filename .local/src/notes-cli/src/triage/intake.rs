//! A dry run's kept answers, so the human reviews before anything is filed: one
//! `{from, raw, text, hash, answer}` object a line in `<state>/inbox-triage/intake-<source>.jsonl`.
//! `hash` (the first 10 hex of sha1 of `<source>TAB<raw>`) names the line to `--report`,
//! `--change` and `apply --only`. A sweep (or `apply`) files a line whose raw words are unchanged
//! by its kept answer, with no model; a line whose words changed is asked afresh. An answer that
//! repeats another line (`line`) keeps that line's key, so the replay can renumber it; one whose
//! line is gone is dropped from the replay and asked again.

use super::cache::key;
use super::line::{is_session, or, DOOR_RC, GATE_RC};
use super::model::clean;
use super::route::want_channel;
use super::{field, Line, Pass, NAME};
use crate::project_tasks::Cause;
use agent_core::day;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;

/// The actions `--change` may set.
const CHANGE_ACTIONS: [&str; 5] = ["file", "dup", "skip", "improvement", "idea"];
const CHANGE_KEYS: [&str; 7] = ["action", "project", "lane", "rows", "id", "why", "plan"];
/// The why of a changed answer whose change gave none.
const CHANGED: &str = "changed on review";

/// A line's name in the review verbs.
fn intake_hash(source: &str, raw: &str) -> String {
    fleet_base::sha1::hex(format!("{source}\t{raw}").as_bytes())[..10].to_string()
}

fn line_key(l: &Line) -> String {
    key(&l.from, &l.raw)
}

/// What a kept answer will do, in words, for `--report`.
fn says(e: &Value) -> String {
    let a = &e["answer"];
    let (x, why) = (field(a, "action"), field(a, "why"));
    let mut s = match x {
        "typed" => "file as written".to_string(),
        "file" => {
            let p = Some(field(a, "project"))
                .filter(|p| !p.is_empty())
                .unwrap_or(field(e, "from"));
            let lane = if field(a, "lane") == "agent" {
                " (agent)"
            } else {
                ""
            };
            let rows: Vec<&str> = a["rows"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            format!("file on {p}{lane}: {}", rows.join(" + "))
        }
        "dup" => match field(a, "line_key") {
            "" => format!(
                "dup of {}",
                Some(field(a, "id"))
                    .filter(|i| !i.is_empty())
                    .unwrap_or("no row")
            ),
            k => format!("dup of the line {}", k.rsplit('\0').next().unwrap_or(k)),
        },
        x => x.to_string(),
    };
    if field(a, "by") == "human" {
        s += &if why.is_empty() || why == CHANGED {
            " (changed)".to_string()
        } else {
            format!(" (changed: {why})")
        };
    } else if x != "typed" && !why.is_empty() {
        s += &format!(" ({why})");
    }
    s
}

/// Is `c` an answer `--change` takes?
fn change_ok(c: &Value) -> bool {
    let Some(o) = c.as_object() else { return false };
    let rows_ok = match o.get("rows") {
        None | Some(Value::Null) => true,
        Some(Value::Array(a)) => a.iter().all(Value::is_string),
        _ => false,
    };
    let action = o.get("action").map_or(Some("file"), Value::as_str);
    o.keys().all(|k| CHANGE_KEYS.contains(&k.as_str()))
        && action.is_some_and(|a| CHANGE_ACTIONS.contains(&a))
        && rows_ok
}

/// The answer `c` makes of kept entry `e`'s: the human's, its why the change's or CHANGED.
fn changed(e: &Value, c: &Map<String, Value>) -> Value {
    let mut a = e["answer"].as_object().cloned().unwrap_or_default();
    a.insert("why".into(), CHANGED.into());
    a.extend(c.clone());
    a.insert("by".into(), "human".into());
    if a.get("action").and_then(Value::as_str) == Some("typed") {
        a.insert("action".into(), "file".into());
    }
    let no_rows = a
        .get("rows")
        .and_then(Value::as_array)
        .is_none_or(Vec::is_empty);
    if a.get("action").and_then(Value::as_str) == Some("file") && no_rows {
        a.insert("rows".into(), json!([field(e, "text")]));
    }
    if c.contains_key("project") {
        a.remove("own");
    }
    if c.contains_key("action") || c.contains_key("id") {
        a.remove("line_key");
    }
    Value::Object(a)
}

/// What the kept answers replay: the typed lines to file as written, the lines to route with
/// their answers (renumbered, `line` pointing into this batch), and the lines left over.
#[derive(Debug, Default, PartialEq)]
struct Replay {
    typed: Vec<Line>,
    lines: Vec<Line>,
    answers: Vec<String>,
    rest: Vec<Line>,
}

fn replay(lines: &[Line], kept: &[Value]) -> Replay {
    let by: HashMap<String, &Line> = lines.iter().map(|l| (line_key(l), l)).collect();
    let pairs: Vec<(&Line, &Value)> = kept
        .iter()
        .filter_map(|e| {
            by.get(&key(field(e, "from"), field(e, "raw")))
                .map(|l| (*l, &e["answer"]))
        })
        .collect();
    let (t, m): (Vec<_>, Vec<_>) = pairs
        .into_iter()
        .partition(|(_, a)| field(a, "action") == "typed");
    let mk: HashSet<String> = m.iter().map(|(l, _)| line_key(l)).collect();
    let r: Vec<_> = m
        .into_iter()
        .filter(|(_, a)| field(a, "line_key").is_empty() || mk.contains(field(a, "line_key")))
        .collect();
    let keys: Vec<String> = r.iter().map(|(l, _)| line_key(l)).collect();
    let done: HashSet<String> = keys
        .iter()
        .cloned()
        .chain(t.iter().map(|(l, _)| line_key(l)))
        .collect();
    let answers = r
        .iter()
        .enumerate()
        .map(|(k, (_, a))| {
            let mut o = a.as_object().cloned().unwrap_or_default();
            let lk = o
                .remove("line_key")
                .and_then(|v| v.as_str().map(String::from))
                .unwrap_or_default();
            o.insert("n".into(), json!(k + 1));
            if !lk.is_empty() {
                o.insert(
                    "line".into(),
                    json!(keys.iter().position(|x| *x == lk).map_or(0, |i| i + 1)),
                );
            }
            Value::Object(o).to_string()
        })
        .collect();
    // Each replayed line takes the first of its words' copies; the others wait as they are.
    let mut first: HashSet<String> = HashSet::new();
    let rest = lines
        .iter()
        .filter(|l| !(done.contains(&line_key(l)) && first.insert(line_key(l))))
        .cloned()
        .collect();
    Replay {
        typed: t.into_iter().map(|(l, _)| l.clone()).collect(),
        lines: r.into_iter().map(|(l, _)| l.clone()).collect(),
        answers,
        rest,
    }
}

impl Pass {
    fn intake_dir(&self) -> PathBuf {
        self.env.state_dir.join(NAME)
    }

    fn intake_cache(&self, source: &str) -> PathBuf {
        self.intake_dir().join(format!("intake-{source}.jsonl"))
    }

    /// The sources with kept answers (a non-empty cache), `--project`'s alone when given.
    fn intake_sources(&self) -> Vec<String> {
        let mut s: Vec<String> = std::fs::read_dir(self.intake_dir())
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.metadata().is_ok_and(|m| m.len() > 0))
            .filter_map(|e| {
                e.file_name().to_str().and_then(|n| {
                    n.strip_prefix("intake-")?
                        .strip_suffix(".jsonl")
                        .map(String::from)
                })
            })
            .filter(|s| self.only.is_empty() || *s == self.only)
            .collect();
        s.sort();
        s
    }

    /// The cache that holds kept answer `h`.
    fn intake_find(&self, h: &str) -> Option<PathBuf> {
        let needle = format!("\"hash\":\"{h}\"");
        self.intake_sources()
            .into_iter()
            .map(|s| self.intake_cache(&s))
            .find(|c| std::fs::read_to_string(c).is_ok_and(|t| t.contains(&needle)))
    }

    /// `entries` (from, raw, text, answer) into their sources' caches, each replacing the kept
    /// answer of the same line; a line cut short is dropped alone.
    fn intake_put(&mut self, entries: Vec<(String, String, String, Value)>) {
        let mut by: BTreeMap<String, Vec<Value>> = BTreeMap::new();
        for (from, raw, text, answer) in entries {
            let hash = intake_hash(&from, &raw);
            by.entry(from.clone()).or_default().push(
                json!({"from": from, "raw": raw, "text": text, "hash": hash, "answer": answer}),
            );
        }
        for (from, add) in by {
            let c = self.intake_cache(&from);
            let drop: HashSet<&str> = add.iter().map(|e| field(e, "hash")).collect();
            // An unreadable file is left as it is: rewriting it from nothing drops every answer.
            let Ok(old) = agent_core::files::read_or_empty(&c) else {
                self.read_failed(&format!("the kept answers {}", c.display()));
                continue;
            };
            let mut out: String = old
                .lines()
                .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                .filter(|e| !drop.contains(field(e, "hash")))
                .map(|e| format!("{e}\n"))
                .collect();
            out.extend(add.iter().map(|e| format!("{e}\n")));
            let wrote = std::fs::create_dir_all(self.intake_dir())
                .and_then(|()| agent_core::files::replace(&c, out));
            if wrote.is_err() {
                self.read_failed(&format!("the kept answers {}", c.display()));
            }
        }
    }

    /// A dry run's route answers kept against their lines, so `apply` writes what it printed.
    /// An `ask` answer is not kept: the human answers it in the ask.
    pub(super) fn intake_keep(&mut self, lines: &[Line], answers: &[String]) {
        let at = |v: &Value| {
            v.as_f64()
                .map(f64::floor)
                .filter(|f| *f >= 1.0)
                .and_then(|f| lines.get(f as usize - 1))
        };
        let mut seen: HashSet<String> = HashSet::new();
        let mut put = Vec::new();
        for a in answers
            .iter()
            .filter_map(|a| serde_json::from_str::<Value>(a).ok())
        {
            let (Some(o), Some(x)) = (a.as_object(), at(&a["n"])) else {
                continue;
            };
            if field(&a, "action") == "ask" || !seen.insert(line_key(x)) {
                continue;
            }
            let mut o = o.clone();
            o.remove("n");
            if let Some(y) = o.remove("line").as_ref().and_then(at) {
                o.insert("line_key".into(), line_key(y).into());
            }
            put.push((
                x.from.clone(),
                x.raw.clone(),
                x.text.clone(),
                Value::Object(o),
            ));
        }
        self.intake_put(put);
    }

    /// A typed line filed as written; a dry run keeps it as such.
    pub(super) fn file_typed(&mut self, l: &Line) {
        if self.dry {
            self.intake_put(vec![(
                l.from.clone(),
                l.raw.clone(),
                l.text.clone(),
                json!({"action": "typed"}),
            )]);
        }
        let mut args: Vec<String> = if is_session(&l.text) {
            vec!["--owner".into(), "agent".into()]
        } else {
            vec!["--want".into(), want_channel(&l.from).into()]
        };
        args.extend(["--why".into(), "typed".into()]);
        match self.file_line(&l.from, &l.raw, &l.text, &args) {
            GATE_RC => self.typed_refused(l),
            DOOR_RC => {
                let how = format!("the door: {}; typed", self.door_why);
                self.leave_for_plan(l, &l.from, "agent", &how, false);
            }
            _ => {}
        }
    }

    /// A typed line the board's intake refused: a red with no evidence waits in its inbox with the
    /// gate's words, since its watch or alert is its record and never an improvement; any other, a red
    /// on a paused board too, goes where a routed line does ([`Pass::gate_refused`]).
    fn typed_refused(&mut self, l: &Line) {
        if !(self.no_evidence() && Cause::of(&l.raw).is_some_and(|c| c.is_red())) {
            self.gate_refused(&l.from, &l.raw, &l.text, &l.from);
            return;
        }
        let last = or(&self.gate_why, "exit 6").lines().last().unwrap_or("");
        let why = format!("the intake gate refused it: {}", clean(last, 160));
        self.say(&format!("{}: left in its inbox, {why}: {}", l.from, l.raw));
        self.left(&l.from, &l.text, &why);
    }

    /// The kept answers whose line is among `lines`, each `apply --only` hash's alone when given.
    fn intake_kept(&mut self, lines: &[Line]) -> Option<Vec<Value>> {
        let mut sources: Vec<&str> = lines.iter().map(|l| l.from.as_str()).collect();
        sources.sort_unstable();
        sources.dedup();
        let mut out = Vec::new();
        for s in sources {
            let c = self.intake_cache(s);
            if !std::fs::metadata(&c).is_ok_and(|m| m.len() > 0) {
                continue;
            }
            let rows: Vec<Value> = lines
                .iter()
                .filter(|l| l.from == s)
                .map(|l| json!({"project": s, "raw": l.raw}))
                .collect();
            match self.answers_kept(&c, s, &rows) {
                Ok(k) => out.extend(k),
                Err(_) => {
                    self.read_failed(&format!("{s}'s kept answers"));
                    return None;
                }
            }
        }
        out.retain(|e| {
            self.only_hashes.is_empty() || self.only_hashes.iter().any(|h| h == field(e, "hash"))
        });
        Some(out)
    }

    /// The lines with a kept answer filed by it, no model; then, outside a dry run, every cache
    /// pruned to the lines still waiting. Returns (no step failed, the lines left to ask).
    pub(super) fn intake_replayed(&mut self, lines: Vec<Line>) -> (bool, Vec<Line>) {
        let any = std::fs::read_dir(self.intake_dir())
            .into_iter()
            .flatten()
            .flatten()
            .any(|e| {
                e.file_name()
                    .to_str()
                    .is_some_and(|n| n.starts_with("intake-") && n.ends_with(".jsonl"))
            });
        if !any {
            return (true, lines);
        }
        let Some(kept) = self.intake_kept(&lines) else {
            return (false, lines);
        };
        let mut ok = true;
        let mut rest = lines;
        if !kept.is_empty() {
            let r = replay(&rest, &kept);
            for l in &r.typed {
                self.file_typed(l);
            }
            if !r.lines.is_empty() && self.route(&r.lines, Some(r.answers)) != 0 {
                ok = false;
            }
            rest = r.rest;
        }
        if !self.dry {
            ok &= self.intake_prune();
        }
        (ok, rest)
    }

    /// The lines waiting in every source with kept answers.
    fn intake_live(&mut self) -> Option<Vec<Line>> {
        let mut all = Vec::new();
        for s in self.intake_sources() {
            if s == "outbox" {
                let got: Vec<Line> =
                    match self.notes_json::<Vec<Value>>(&["outbox", "list", "--json"]) {
                        Ok(v) => v
                            .iter()
                            .map(|o| Line {
                                from: "outbox".into(),
                                raw: field(o, "raw").into(),
                                text: field(o, "text").into(),
                                ..Default::default()
                            })
                            .collect(),
                        Err(e) => {
                            self.fail(&format!("notes outbox list failed: {e}"));
                            return None;
                        }
                    };
                all.extend(got);
            } else {
                all.extend(self.project_inbox(&s)?);
            }
        }
        Some(all)
    }

    /// Each cache rewritten to the answers whose line still waits, removed when none does.
    fn intake_prune(&mut self) -> bool {
        let Some(live) = self.intake_live() else {
            return false;
        };
        for s in self.intake_sources() {
            let c = self.intake_cache(&s);
            let rows: Vec<Value> = live
                .iter()
                .filter(|l| l.from == s)
                .map(|l| json!({"project": s, "raw": l.raw}))
                .collect();
            let Ok(kept) = self.answers_kept(&c, &s, &rows) else {
                self.read_failed(&format!("{s}'s kept answers"));
                return false;
            };
            let wrote = if kept.is_empty() {
                std::fs::remove_file(&c)
            } else {
                std::fs::write(
                    &c,
                    kept.iter().map(|v| format!("{v}\n")).collect::<String>(),
                )
            };
            if wrote.is_err() {
                self.read_failed(&format!("the kept answers {}", c.display()));
                return false;
            }
        }
        true
    }

    /// `apply`: the kept answers filed, every line with none left for the next dry run.
    pub(super) fn intake_apply_pass(&mut self) -> bool {
        let mut ok = true;
        for h in self.only_hashes.clone() {
            if self.intake_find(&h).is_none() {
                self.say(&format!("no kept answer {h}; --report lists them"));
                ok = false;
            }
        }
        let Some(b) = self.board(&[]) else {
            return false;
        };
        self.board_v = b;
        let Some(off) = self.inbox_off() else {
            return false;
        };
        let Some(live) = self.intake_live() else {
            return false;
        };
        let live = live
            .into_iter()
            .filter(|l| !off.contains(&l.from))
            .collect();
        let (k, rest) = self.intake_replayed(live);
        if self.only_hashes.is_empty() && !rest.is_empty() {
            self.say(&format!(
                "{} waiting lines have no kept answer and are left; a --dry-run asks about them",
                rest.len()
            ));
        }
        ok && k
    }

    /// `--change <hash> <json>`: kept answer `h` becomes the human's.
    pub(super) fn intake_change(&mut self, h: &str, j: &str) -> i32 {
        let c: Value = serde_json::from_str(j).unwrap_or(Value::Null);
        if !change_ok(&c) {
            self.say("--change takes a JSON object of action (file, dup, skip, improvement, idea), project, lane, rows, id, why, plan");
            return 2;
        }
        let Some(f) = self.intake_find(h) else {
            self.say(&format!("no kept answer {h}; --report lists them"));
            return 1;
        };
        let c = c.as_object().cloned().unwrap_or_default();
        let out: Option<String> = std::fs::read_to_string(&f).ok().map(|t| {
            t.lines()
                .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                .map(|mut e| {
                    if field(&e, "hash") == h {
                        e["answer"] = changed(&e, &c);
                    }
                    format!("{e}\n")
                })
                .collect()
        });
        if out.is_none_or(|o| agent_core::files::replace(&f, o).is_err()) {
            self.say(&format!("answer {h} not changed"));
            return 1;
        }
        self.say(&format!("answer {h} changed; apply --only {h} files it"));
        0
    }

    /// `--report [--json]`: the kept answers whose line still waits, by source.
    pub(super) fn intake_report(&mut self, as_json: bool) -> i32 {
        let Some(live) = self.intake_live() else {
            return 1;
        };
        let Some(kept) = self.intake_kept(&live) else {
            return 1;
        };
        if as_json {
            let v: Vec<Value> = kept
                .iter()
                .map(|e| {
                    let mut e = e.clone();
                    e["says"] = says(&e).into();
                    e
                })
                .collect();
            println!("{}", Value::Array(v));
            return 0;
        }
        let cell = |s: &str| s.replace(['|', '\n'], "/");
        println!("# Intake answers, {}\n", day::text(day::today()));
        println!("Kept answers: {} of the {} lines waiting where a dry run kept any. `apply --only <hash>` files one; `--change <hash> <json>` sets your own answer first.", kept.len(), live.len());
        for (from, g) in super::grouped(&kept, |e| field(e, "from").to_string()) {
            println!("\n## {from}\n\n| hash | answer | line |\n|---|---|---|");
            for e in g {
                println!(
                    "| {} | {} | {} |",
                    field(&e, "hash"),
                    cell(&says(&e)),
                    cell(field(&e, "text"))
                );
            }
        }
        0
    }
}

#[cfg(test)]
mod steps;
#[cfg(test)]
mod tests {
    use super::*;

    fn line(from: &str, raw: &str) -> Line {
        Line {
            from: from.into(),
            raw: raw.into(),
            text: raw.into(),
            ..Default::default()
        }
    }

    fn kept(from: &str, raw: &str, answer: Value) -> Value {
        json!({"from": from, "raw": raw, "text": raw, "hash": intake_hash(from, raw), "answer": answer})
    }

    /// A pass whose last filing the board refused with `words`; dry, so it writes nothing.
    fn refused_with(words: &str) -> Pass {
        Pass {
            dry: true,
            gate_why: words.into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_typed_red_the_gate_refuses_is_left_and_counted() {
        let words = format!("error: agent-runtime {}", crate::gate::GATE_MARK);
        let mut p = refused_with(&words);
        p.typed_refused(&line(
            "agent-runtime",
            "- [ ] check(watch): x tripped <!-- cause:watch:x origin:fleet-bench -->",
        ));
        assert_eq!((p.kept, p.left_why.as_str()), (1, ""));
    }

    #[test]
    fn a_typed_red_its_paused_board_refuses_waits_on_the_pause() {
        // Its why must read `paused:`, or the line is still held once the board reopens.
        let mut p = refused_with("error: agent-runtime is paused for intake");
        p.typed_refused(&line(
            "agent-runtime",
            "- [ ] check(watch): x tripped <!-- cause:watch:x origin:fleet-bench -->",
        ));
        assert_eq!(p.kept, 1);
        assert!(p.left_why.starts_with("paused: agent-runtime: "));
    }

    #[test]
    fn the_hash_is_the_first_ten_hex_of_sha1_of_source_tab_raw() {
        // printf 'p\t- a' | sha1sum
        assert_eq!(
            intake_hash("p", "- a"),
            fleet_base::sha1::hex(b"p\t- a")[..10]
        );
        assert_eq!(intake_hash("p", "- a").len(), 10);
    }

    #[test]
    fn the_replay_renumbers_and_points_a_repeat_at_its_line_and_drops_one_whose_line_is_gone() {
        let lines = vec![
            line("p", "a"),
            line("p", "b"),
            line("p", "c"),
            line("p", "a"),
            line("q", "t"),
        ];
        let k = vec![
            kept(
                "p",
                "b",
                json!({"action": "dup", "line_key": key("p", "c")}),
            ),
            kept("p", "c", json!({"action": "file", "rows": ["c"]})),
            kept(
                "p",
                "a",
                json!({"action": "dup", "line_key": key("p", "gone")}),
            ),
            kept("q", "t", json!({"action": "typed"})),
        ];
        let r = replay(&lines, &k);
        assert_eq!(r.typed, vec![line("q", "t")]);
        assert_eq!(r.lines, vec![line("p", "b"), line("p", "c")]);
        let a: Vec<Value> = r
            .answers
            .iter()
            .map(|a| serde_json::from_str(a).unwrap())
            .collect();
        assert_eq!(
            a,
            vec![
                json!({"action": "dup", "line": 2, "n": 1}),
                json!({"action": "file", "n": 2, "rows": ["c"]})
            ]
        );
        // both copies of a wait (its answer was dropped), as do the lines with none
        assert_eq!(r.rest, vec![line("p", "a"), line("p", "a")]);
    }

    #[test]
    fn a_change_is_the_humans_and_a_typed_answer_becomes_a_file_of_its_words() {
        let e = kept(
            "p",
            "x",
            json!({"action": "typed", "own": "o", "line_key": "k"}),
        );
        let c = json!({"project": "q"});
        let a = changed(&e, c.as_object().unwrap());
        assert_eq!(
            a,
            json!({"action": "file", "by": "human", "why": CHANGED, "project": "q", "rows": ["x"], "line_key": "k"})
        );
        assert_eq!(
            says(&json!({"from": "p", "answer": a})),
            "file on q: x (changed)"
        );
        assert!(change_ok(&json!({"action": "skip", "why": "w"})));
        assert!(!change_ok(&json!({"action": "ask"})));
        assert!(!change_ok(&json!({"rows": [1]})));
        assert!(!change_ok(&json!({"n": 1})));
    }

    #[test]
    fn says_names_a_dup_by_its_line_or_row_and_the_models_why() {
        let d = |a: Value| says(&json!({"from": "p", "answer": a}));
        assert_eq!(
            d(json!({"action": "dup", "line_key": key("p", "- [ ] b")})),
            "dup of the line - [ ] b"
        );
        assert_eq!(
            d(json!({"action": "dup", "id": "ar-1", "why": "same"})),
            "dup of ar-1 (same)"
        );
        assert_eq!(
            d(json!({"action": "file", "lane": "agent", "rows": ["a", "b"]})),
            "file on p (agent): a + b"
        );
        assert_eq!(
            d(json!({"action": "skip", "by": "human", "why": "noise"})),
            "skip (changed: noise)"
        );
    }

    /// A dry pass with its own empty state directory.
    fn dry_in(name: &str) -> (PathBuf, Pass) {
        let dir = std::env::temp_dir().join(format!("triage-intake-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut p = refused_with("");
        p.env.state_dir = dir.clone();
        (dir, p)
    }

    fn cached(p: &Pass, source: &str) -> Vec<Value> {
        let text = std::fs::read_to_string(p.intake_cache(source)).unwrap_or_default();
        text.lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn put(p: &mut Pass, from: &str, raw: &str, answer: Value) {
        p.intake_put(vec![(from.into(), raw.into(), raw.into(), answer)]);
    }

    #[test]
    fn a_new_answer_replaces_its_lines_old_one_and_a_cut_line_goes_alone() {
        let (dir, mut p) = dry_in("put");
        let (old, new) = (json!({"action": "skip"}), json!({"action": "typed"}));
        put(&mut p, "p", "a", old.clone());
        put(&mut p, "p", "b", old.clone());
        let text = std::fs::read_to_string(p.intake_cache("p")).unwrap();
        std::fs::write(p.intake_cache("p"), format!("{text}{{\"hash\": \"01")).unwrap();
        put(&mut p, "p", "a", new.clone());
        put(&mut p, "q", "a", old.clone());
        assert_eq!(
            cached(&p, "p"),
            [kept("p", "b", old.clone()), kept("p", "a", new)]
        );
        assert_eq!(cached(&p, "q"), [kept("q", "a", old)]);
        assert_eq!(p.failed, 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_dry_runs_answers_are_kept_by_line_but_an_ask_is_not() {
        let (dir, mut p) = dry_in("keep");
        let lines = [line("p", "a"), line("p", "b"), line("p", "c")];
        let answers = [
            r#"{"n": 1, "action": "dup", "line": 2}"#,
            r#"{"n": 1, "action": "skip"}"#,
            r#"{"n": 2, "action": "ask"}"#,
            r#"{"n": 3, "action": "dup", "line": 9}"#,
            r#"{"n": 0, "action": "skip"}"#,
            r#"{"n": 4, "action": "skip"}"#,
            "chatter",
        ]
        .map(String::from);
        p.intake_keep(&lines, &answers);
        let to_b = json!({"action": "dup", "line_key": key("p", "b")});
        let want = [
            kept("p", "a", to_b),
            kept("p", "c", json!({"action": "dup"})),
        ];
        assert_eq!(cached(&p, "p"), want);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_kept_answer_is_found_by_its_hash_in_the_sources_asked_about() {
        let (dir, mut p) = dry_in("find");
        assert!(p.intake_sources().is_empty());
        put(&mut p, "q", "a", json!({"action": "typed"}));
        put(&mut p, "p", "a", json!({"action": "typed"}));
        std::fs::write(p.intake_cache("empty"), "").unwrap();
        std::fs::write(p.intake_dir().join("link-p.jsonl"), "{}\n").unwrap();
        assert_eq!(p.intake_sources(), ["p", "q"]);
        let q = intake_hash("q", "a");
        assert_eq!(p.intake_find(&q), Some(p.intake_cache("q")));
        assert_eq!(p.intake_find("0123456789"), None);
        p.only = "p".into();
        assert_eq!(p.intake_sources(), ["p"]);
        assert_eq!(p.intake_find(&q), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_change_rewrites_only_the_answer_it_names() {
        let (dir, mut p) = dry_in("change");
        let skip = json!({"action": "skip"});
        put(&mut p, "p", "a", skip.clone());
        put(&mut p, "p", "b", skip.clone());
        let a = intake_hash("p", "a");
        assert_eq!(p.intake_change(&a, "not json"), 2);
        assert_eq!(p.intake_change(&a, r#"{"action": "ask"}"#), 2);
        assert_eq!(p.intake_change("0123456789", "{}"), 1);
        assert_eq!(p.intake_change(&a, r#"{"action": "idea", "why": "w"}"#), 0);
        let idea = json!({"action": "idea", "why": "w", "by": "human"});
        assert_eq!(
            cached(&p, "p"),
            [kept("p", "a", idea), kept("p", "b", skip)]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_kept_typed_line_is_filed_as_written_and_the_others_are_asked() {
        let (dir, mut p) = dry_in("replay");
        let lines = vec![line("p", "a"), line("p", "b"), line("q", "a")];
        assert_eq!(p.intake_replayed(lines.clone()), (true, lines.clone()));
        p.file_typed(&lines[0]);
        assert_eq!(p.filed, 1);
        assert_eq!(
            cached(&p, "p"),
            [kept("p", "a", json!({"action": "typed"}))]
        );
        assert_eq!(p.intake_replayed(lines.clone()), (true, lines[1..].into()));
        assert_eq!(p.filed, 2);
        // an apply of other answers leaves it
        p.only_hashes = vec![intake_hash("p", "b")];
        assert_eq!(p.intake_kept(&lines), Some(vec![]));
        p.only_hashes.push(intake_hash("p", "a"));
        assert_eq!(p.intake_kept(&lines).map(|k| k.len()), Some(1));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn says_names_a_typed_line_a_row_less_dup_and_a_named_project() {
        let d = |a: Value| says(&json!({"from": "p", "answer": a}));
        let typed = json!({"action": "typed", "why": "typed"});
        assert_eq!(d(typed), "file as written");
        assert_eq!(d(json!({"action": "dup"})), "dup of no row");
        let filed = json!({"action": "file", "project": "q", "rows": ["a"]});
        assert_eq!(d(filed), "file on q: a");
        assert_eq!(
            d(json!({"action": "skip", "by": "human"})),
            "skip (changed)"
        );
    }
}
