//! What row-state reads: the board, the queue, the walk, the verdicts, the gates and the asks, as
//! the facts rowstate_contract.rs judges the rows by. A read that fails is an Err naming it, never
//! a row with the wrong owner.

use super::board::draft_scope;
use super::candidates::{self, Input};
use super::rowstate_contract::{Contract, Facts, Judged, Skip};
use super::stalled::{id_of, linked, plan_wait, reads, walk, Id};
use super::{covered, picks, sys, verbs};
use crate::ask::list;
use crate::links_rules::gated_rows;
use crate::switches;
use agent_core::asks::Scope;
use fleet_base::call::say;
use fleet_base::clock;
use fleet_base::json::{self, field, Value};
use fleet_base::var;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::ErrorKind;

/// `{board_unowned_rows, counts, rows}`, and whether the count is above 0.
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
    let list = |name| var(name).split_whitespace().map(String::from).collect();
    let begun = linked(r.items.iter().filter(|it| field(it, "state") != "queued"));
    let mut facts = Facts {
        queued: r.linked.difference(&begun).cloned().collect(),
        gated: gated_rows(&r.board, crate::planlinks::BOARD_GATED_RE),
        story: story(&r.items),
        linked: r.linked,
        items: r.items,
        gates: r.gates,
        plan_wait: plan_wait(),
        profiles: list("DISPATCH_PROFILES"),
        plan_rules: list("DISPATCH_PLAN_RULES"),
        human_rules: list("DISPATCH_HUMAN_RULES"),
        ..Facts::default()
    };
    projects(&mut facts, &r.board)?;
    listed(&mut facts, input, &r.board_text)?;
    facts.judged = judged()?;
    facts.asked = asked(&facts.gates)?;
    facts.capabilities = capabilities()?;
    facts.machine_waits = machine_waits(&agent_core::asks::root(), clock::now());
    let value = Contract::new(&facts, &r.board).report();
    let over = over(&value);
    Ok(Report { value, over })
}

/// Completed machine waits supply the p99; no history means no measured stuck threshold.
fn machine_waits(root: &std::path::Path, now: i64) -> HashMap<String, bool> {
    use agent_core::asks::{files, Ask};
    let asks: Vec<Ask> = files(root, Scope::All)
        .iter()
        .filter_map(|p| Ask::read(p))
        .filter(Ask::machine_wait)
        .collect();
    let mut elapsed: Vec<i64> = asks
        .iter()
        .filter_map(|a| {
            if a.get("status") != "answered" || a.get("judge_rule") != "check" {
                return None;
            }
            let start = clock::iso_epoch(a.get("created"))?;
            let end = clock::iso_epoch(a.get("answered_at"))?;
            (end >= start).then_some(end - start)
        })
        .collect();
    elapsed.sort_unstable();
    let p99 = agent_core::percentile(&elapsed, 99).copied();
    asks.iter()
        .filter(|a| a.get("status") == "pending")
        .map(|a| {
            let overdue = clock::iso_epoch(a.get("created"))
                .zip(p99)
                .is_some_and(|(start, limit)| now - start > limit);
            (a.get("id").to_lowercase(), overdue)
        })
        .collect()
}

/// Whether a record's count is above 0, the Board contract's bar.
pub(super) fn over(record: &Value) -> bool {
    record.at("board_unowned_rows").f() > 0.0
}

/// The live items with no row.
fn story(items: &[Value]) -> HashSet<String> {
    items
        .iter()
        .filter(|it| field(it, "state") != "done" && field(it, "row").is_empty())
        .map(|it| field(it, "slug").to_string())
        .collect()
}

/// The board's rows, those held in `## Waiting` too.
fn all_rows(board: &Value) -> impl Iterator<Item = &Value> {
    let held = board.at("waiting").items().iter();
    board.at("rows").items().iter().chain(held)
}

/// Why dispatch takes nothing of each project with an agent row, and the rows it still takes of a draft.
fn projects(facts: &mut Facts, board: &Value) -> Result<(), String> {
    let agent: Vec<&Value> = all_rows(board)
        .filter(|r| field(r, "owner") == "agent")
        .collect();
    let names: BTreeSet<&str> = agent.iter().map(|r| field(r, "project")).collect();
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
    for (project, why, draft) in unlisted {
        if draft {
            facts.rollup.extend(rollup(board, &project));
            facts.drafts.insert(project.clone());
        }
        facts.unlisted.insert(project, why);
    }
    Ok(())
}

/// The rows of the draft `project` that dispatch may start ([`draft_scope`]).
fn rollup(board: &Value, project: &str) -> Vec<Id> {
    let own = all_rows(board).filter(|r| field(r, "project") == project);
    let lines: Vec<String> = own
        .map(|r| format!("{}\t{}", field(r, "id"), field(r, "raw")))
        .collect();
    let ids = draft_scope(&lines.join("\n")).into_iter();
    ids.map(|id| (project.to_string(), id)).collect()
}

/// Every row suggest lists, verdicts aside, and the row ahead of each in its area. Picks starts one
/// row a free area, the first in rank, so each other row of it names that one (ar-8230); it reads the
/// ranking day_rows (picks.rs) cuts, tier-3 rows included (ar-10337). Both walks read `board`, the
/// report's one `notes board --json` (ar-11545).
fn listed(facts: &mut Facts, input: &str, board: &str) -> Result<(), String> {
    let rows = walk(input, board).map_err(|()| "fleet-dispatch candidates failed")?;
    let free = |r: &&Value| {
        let holds = ["off", "gate_wait", "nobody"];
        r.at("plan") != &Value::Bool(true) && holds.iter().all(|k| field(r, k).is_empty())
    };
    let free: Vec<Value> = rows.iter().filter(free).cloned().collect();
    let ranked = match picks::day_ranked(Input::parse(input).reading(board), free) {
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
    let sig = verbs::sig().ok();
    let policy = verbs::judge_files().map(|f| f.0).unwrap_or_default();
    let rules = crate::judge::rules(&policy);
    let agent = verdicts.iter().filter(|v| field(v, "owner") == "agent");
    let held = agent.filter_map(|v| Some((id_of(v), holds(v, sig.as_deref(), &rules)?)));
    Ok(held.collect())
}

fn holds(v: &Value, sig: Option<&str>, rules: &[String]) -> Option<Judged> {
    let (line, dsig) = candidates::in_force(v, sig, rules)?;
    match field(v, "verdict") {
        "failed" => {
            return Some(Judged {
                line,
                dsig,
                skip: None,
            })
        }
        "skip" => {}
        _ => return None,
    }
    let or = |k: &str, unset: &str| v.at(k).as_str().unwrap_or(unset).to_string();
    let agent_only = v.at("agent_only") == &Value::Bool(true);
    let capability = if agent_only {
        ""
    } else {
        field(v, "capability")
    };
    Some(Judged {
        line,
        dsig,
        skip: Some(Skip {
            rule: or("rule", "skip"),
            capability: capability.to_string(),
            agent_only,
            fits: matches!(field(v, "size"), "S" | "M")
                && v.at("clear") == &Value::Bool(true)
                && agent_only
                && !field(v, "area").is_empty(),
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
    let (_, doc) =
        verbs::judge_files().map_err(|_| "the dispatch conf did not read".to_string())?;
    let keys = agent_core::capabilities::keys(&doc);
    if keys.is_empty() {
        return Err(format!(
            "no key in the human-only table of {}",
            doc.display()
        ));
    }
    Ok(keys)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn machine_waits_use_completed_check_p99_and_no_guessed_threshold() {
        let scratch = fleet_base::test_util::Scratch::new("machine-waits");
        let root = &scratch.0;
        let dir = root.join("demo");
        std::fs::create_dir_all(&dir).unwrap();
        let write = |id: &str, extra: &str| {
            std::fs::write(dir.join(format!("{id}.md")), format!(
                "id: {id}\nkind: gate\ncheck: true\nhost: worker\ncreated: 2026-12-31T00:00:00-0800\n{extra}"
            )).unwrap();
        };
        let start = clock::iso_epoch("2026-12-31T00:00:00-0800").unwrap();
        write("Build", "status: pending\n");
        assert_eq!(
            machine_waits(root, start + 10000).get("build"),
            Some(&false)
        );
        write(
            "past",
            "status: answered\njudge_rule: check\nanswered_at: 2026-12-31T00:01:00-0800\n",
        );
        write(
            "human",
            "status: answered\njudge_rule: knowledge\nanswered_at: 2026-12-31T23:00:00-0800\n",
        );
        write(
            "pi",
            "status: pending\njudge_type: human_physical_action\njudge_rule: knowledge\n",
        );
        assert_eq!(
            machine_waits(root, start + 60),
            HashMap::from([("build".into(), false)])
        );
        assert_eq!(
            machine_waits(root, start + 61),
            HashMap::from([("build".into(), true)])
        );
    }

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
