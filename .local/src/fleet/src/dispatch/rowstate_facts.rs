//! What row-state reads: the board, the queue, the walk, the verdicts, the gates and the asks, as
//! the facts rowstate_contract.rs judges the rows by. A read that fails is an Err naming it, never
//! a row with the wrong owner.

use super::candidates::{self, Input};
use super::rowstate_contract::{bare_asks, Contract, Facts, Judged, Skip};
use super::stalled::{id_of, plan_wait, reads, walk, Id};
use super::suggest::word;
use super::{covered, picks, sys, verbs};
use crate::ask::{cli::human_decision, due::SHEET_Q, list};
use crate::call::say;
use crate::clock;
use crate::json::{self, Value};
use crate::links_rules::gated_rows;
use crate::{switches, var};
use agent_core::asks::Scope;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::ErrorKind;
use std::path::Path;

/// `{board_unowned_rows, counts, rows}`, and whether the count is over the bar.
pub(super) struct Report {
    pub(super) value: Value,
    pub(super) over: bool,
}

/// The contract over the board as it stands; `input` is a walk's stdin, `gates GS GS idle`.
pub(super) fn report(input: &str) -> Result<Report, String> {
    let r = reads(input)?;
    if r.board.get("open_of").is_none() {
        return Err("notes board --json has no open_of, so no parent row is known".into());
    }
    let bar = bar()?;
    let mut facts = Facts {
        gated: gated_rows(&r.board, &var("BOARD_GATED_RE")),
        story: story(&r.items),
        linked: r.linked,
        items: r.items,
        gates: r.gates,
        plan_wait: plan_wait(),
        profiles: words("DISPATCH_PROFILES"),
        plan_rules: words("DISPATCH_PLAN_RULES"),
        human_rules: words("DISPATCH_HUMAN_RULES"),
        ..Facts::default()
    };
    projects(&mut facts, &r.board)?;
    listed(&mut facts, input)?;
    facts.judged = judged()?;
    facts.asked = asked(&facts.gates)?;
    facts.capabilities = capabilities()?;
    let value = Contract::new(&facts, &r.board).report();
    let over = over(&value, bar);
    Ok(Report { value, over })
}

/// Whether a record's count is over `bar`.
pub(super) fn over(record: &Value, bar: f64) -> bool {
    record.at("board_unowned_rows").f() > bar
}

/// board_unowned_rows_max of the kpi thresholds, a settings store override on top.
pub(super) fn bar() -> Result<f64, String> {
    let file = var("KPI_THRESHOLDS");
    let lines = crate::front::settings()
        .and_then(|s| s.kpi_lines(Path::new(&file)))
        .map_err(|e| {
            agent_core::settings::say(sys::TOOL, &e);
            "a kpi override in the settings store is malformed"
        })?;
    let name = "board_unowned_rows_max";
    let bar = lines
        .lines()
        .find_map(|l| l.strip_prefix(name)?.strip_prefix('='))
        .filter(|b| !b.is_empty())
        .ok_or_else(|| format!("no {name} in {file} or the settings store"))?;
    let whole = bar.bytes().all(|b| b.is_ascii_digit());
    let n = whole.then(|| bar.parse().ok()).flatten();
    n.ok_or_else(|| format!("{name} in {file} is not a whole number ({bar})"))
}

fn words(name: &str) -> Vec<String> {
    var(name).split_whitespace().map(str::to_string).collect()
}

/// The live items with no row.
fn story(items: &[Value]) -> HashSet<String> {
    items
        .iter()
        .filter(|it| word(it, "state") != "done" && word(it, "row").is_empty())
        .map(|it| word(it, "slug").to_string())
        .collect()
}

/// Why dispatch takes nothing of each project with an agent row, and the decision sheets the human
/// answered among the bare #ask/<id> gates of those projects' open rows.
fn projects(facts: &mut Facts, board: &Value) -> Result<(), String> {
    let rows = board.at("rows").items().iter();
    let agent: Vec<&Value> = rows.filter(|r| word(r, "owner") == "agent").collect();
    let names: BTreeSet<&str> = agent.iter().map(|r| word(r, "project")).collect();
    let off = var("DISPATCH_OFF_PROJECTS");
    let named = names.iter().filter(|p| covered::turned_off(&off, p));
    facts.off = named
        .map(|p| (p.to_string(), switches::off_why(p)))
        .collect();
    let names: Vec<&str> = names.into_iter().collect();
    let unlisted = covered::unlisted_projects(&names).map_err(|why| {
        say(sys::TOOL, &why);
        "notes projects failed, so which projects dispatch lists is unknown"
    })?;
    facts.unlisted = unlisted.into_iter().collect();
    let asks: BTreeSet<&str> = agent
        .into_iter()
        .filter(|r| word(r, "state") == "open")
        .filter(|r| {
            let p = word(r, "project");
            facts.off.contains_key(p) || facts.unlisted.contains_key(p)
        })
        .flat_map(bare_asks)
        .collect();
    let root = agent_core::asks::root();
    let sheets = asks.into_iter().filter(|id| {
        let said = human_decision(&root, id);
        said.lines().any(|l| l.starts_with(SHEET_Q))
    });
    facts.sheets = sheets.map(str::to_string).collect();
    Ok(())
}

/// Every row suggest lists, verdicts aside, and the row ahead of each in its area. Picks starts one
/// row a free area, the first in rank, so each other row of it names that one (ar-8230); it reads the
/// ranking day_picks cuts, tier-3 rows included (ar-10337).
fn listed(facts: &mut Facts, input: &str) -> Result<(), String> {
    let rows = walk(input).map_err(|()| "fleet-dispatch candidates failed")?;
    let free = |r: &&Value| {
        let holds = ["off", "gate_wait", "nobody"];
        r.at("plan") != &Value::Bool(true) && holds.iter().all(|k| word(r, k).is_empty())
    };
    let free: Vec<Value> = rows.iter().filter(free).cloned().collect();
    let ranked = match picks::day_ranked(Input::parse(input), free) {
        Ok((0, ranked)) => ranked,
        failed => {
            if let Err(why) = failed {
                say(sys::TOOL, &why);
            }
            return Err("picks over the candidates failed".into());
        }
    };
    facts.ahead = ahead(ranked);
    facts.candidates = rows.into_iter().map(|r| (id_of(&r), r)).collect();
    Ok(())
}

/// Each row a higher one of its area holds back, with that one's key and the area. A row that passes
/// a floor the head does not is not held by it.
fn ahead(ranked: Vec<Value>) -> HashMap<Id, (String, String)> {
    let floors = |r: &Value| {
        let gated = r.at("gated") == &Value::Bool(true);
        [gated, r.at("cleanup").as_f64() == Some(0.0)]
    };
    let mut out = HashMap::new();
    for group in json::group_by(ranked, picks::area_key) {
        let Some((head, rest)) = group.split_first() else {
            continue;
        };
        let passed = floors(head);
        for r in rest {
            if floors(r)
                .iter()
                .zip(passed)
                .all(|(own, first)| !own || first)
            {
                out.insert(id_of(r), (head.at("key").text(), r.at("area").text()));
            }
        }
    }
    out
}

/// The verdict in force on each agent row that holds it, the one picks reads, so this card and picks
/// agree (ar-10761).
fn judged() -> Result<HashMap<Id, Judged>, String> {
    let verdicts = candidates::latest()
        .map_err(|_| format!("the verdict cache {} did not parse", var("VERDICTS")))?;
    // With no policy sig a skip holds by its rule alone.
    let sig = verbs::sig().ok();
    let rules = crate::judge::rules(Path::new(&var("DISPATCH_POLICY")));
    let agent = verdicts.iter().filter(|v| word(v, "owner") == "agent");
    let held = agent.filter_map(|v| Some((id_of(v), holds(v, sig.as_deref(), &rules)?)));
    Ok(held.collect())
}

fn holds(v: &Value, sig: Option<&str>, rules: &[String]) -> Option<Judged> {
    let (said, rule) = (word(v, "verdict"), word(v, "rule"));
    if said == "failed" {
        return Some(Judged {
            line: "*".into(),
            dsig: "*".into(),
            skip: None,
        });
    }
    let policy = v.at("policy").as_str();
    let in_force = (policy.is_some() && policy == sig) || candidates::usable(said, rule, rules);
    if said != "skip" || !in_force {
        return None;
    }
    let or = |k: &str, unset: &str| v.at(k).as_str().unwrap_or(unset).to_string();
    let agent_only = v.at("agent_only") == &Value::Bool(true);
    let capability = if agent_only {
        ""
    } else {
        word(v, "capability")
    };
    Some(Judged {
        line: or("line", ""),
        dsig: or("dsig", "*"),
        skip: Some(Skip {
            rule: or("rule", "skip"),
            capability: capability.to_string(),
            agent_only,
            fits: matches!(word(v, "size"), "S" | "M")
                && v.at("clear") == &Value::Bool(true)
                && agent_only
                && !word(v, "area").is_empty(),
            reason: v.at("reason").as_str().map(str::to_string),
            call: or("judge_call", ""),
        }),
    })
}

/// The words of the open asks, read only when an #rbw/ gate waits, since that gate's clearer is an
/// ask the human answers. An asks dir that cannot be read is no fact: every key would read unasked.
fn asked(gates: &candidates::Gates) -> Result<HashSet<String>, String> {
    if !gates.secret_waits() {
        return Ok(HashSet::new());
    }
    let root = agent_core::asks::root();
    if let Err(e) = std::fs::read_dir(&root) {
        if e.kind() != ErrorKind::NotFound {
            return Err(format!("the asks in {} could not be read", root.display()));
        }
    }
    let open = list::Filter {
        want: list::Want::Open,
        ..list::Filter::default()
    };
    let now = clock::now().max(0).unsigned_abs();
    let rows = list::rows(&root, Scope::All, &open, now).join("\n");
    let word = |c: char| c.is_ascii_alphanumeric() || "_.-".contains(c);
    let words = rows.split(|c| !word(c));
    Ok(words.map(|w| w.trim_end_matches('.').to_string()).collect())
}

/// No key read is no fact: with none, every keyed skip would read as a decision and go to an ask.
fn capabilities() -> Result<Vec<String>, String> {
    let doc = var("DISPATCH_CAPABILITIES_DOC");
    let keys = agent_core::capabilities::keys(Path::new(&doc));
    if keys.is_empty() {
        return Err(format!("no key in the human-only table of {doc}"));
    }
    Ok(keys)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(text: &str) -> Value {
        json::parse(text).unwrap()
    }

    #[test]
    fn the_first_row_of_an_area_is_ahead_of_the_others_but_not_of_one_past_a_floor_it_fails() {
        let row = |key: &str, more: &str| {
            one(&format!(
                r#"{{"project":"game","key":"{key}","area":"hud","cleanup":1{more}}}"#
            ))
        };
        let by = ahead(vec![
            row("gm-1", ""),
            row("gm-2", ""),
            row("gm-3", r#","gated":true"#),
            one(r#"{"project":"game","key":"gm-4","area":""}"#),
            one(r#"{"project":"game","key":"gm-5","area":""}"#),
        ]);
        let id: Id = ("game".into(), "gm-2".into());
        assert_eq!(by.get(&id), Some(&("gm-1".into(), "hud".into())));
        // NEGATIVE CONTROL: the head, a gated row behind an ungated head, and rows with no area
        assert_eq!(by.len(), 1);
    }

    #[test]
    fn a_failure_holds_any_text_and_a_skip_holds_while_its_policy_or_rule_stands() {
        let rules = ["waits".to_string()];
        let read = |v: &str| holds(&one(v), Some("sig"), &rules);
        let failed = read(r#"{"verdict":"failed","line":"x"}"#).unwrap();
        assert_eq!((failed.line.as_str(), failed.skip.is_none()), ("*", true));
        let fits = r#"{"verdict":"skip","rule":"waits","line":"l","size":"S","clear":true,"agent_only":true,"area":"a","capability":"rbw"}"#;
        let skip = read(fits).unwrap();
        assert_eq!((skip.line.as_str(), skip.dsig.as_str()), ("l", "*"));
        let skip = skip.skip.unwrap();
        assert!(skip.fits && skip.agent_only && skip.capability.is_empty());
        assert!(read(r#"{"verdict":"skip","rule":"gone","policy":"sig"}"#).is_some());
        // NEGATIVE CONTROL: a rule and a policy both gone, and a dispatch, hold nothing
        assert!(read(r#"{"verdict":"skip","rule":"gone","policy":"old"}"#).is_none());
        assert!(read(r#"{"verdict":"dispatch","rule":"waits"}"#).is_none());
    }

    #[test]
    fn a_story_item_is_live_and_names_no_row() {
        let items = [
            one(r#"{"slug":"a","state":"queued"}"#),
            one(r#"{"slug":"b","state":"done"}"#),
            one(r#"{"slug":"c","state":"running","row":"game:gm-1"}"#),
        ];
        assert_eq!(story(&items), HashSet::from(["a".to_string()]));
    }
}
