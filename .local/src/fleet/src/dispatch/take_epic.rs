//! Taking an epic row on by lifecycle.md "Taking an epic on", never as one item: the epic row stays open,
//! and no session holds the whole epic.

use super::covered;
use super::promote::{skip, Row, Rules};
use super::sys;
use super::walkload::Kinds;
use crate::links_rules::gated_rows;
use crate::planlinks::{self, BOARD_GATED_RE};
use crate::queue::owners::Item;
use crate::queue::{admit, epicplans, story};
use agent_core::caller::base;
use fleet_base::call::say;
use fleet_base::json::{self, field, Value};
use std::path::Path;

/// Take the epic `r` names on, the first path that fits:
/// 1. the human first: an open `decide(` leaf holds it, and nothing is taken.
/// 2. a plan chain (`chains`).
/// 3. the board (`leaves_on`): its agent-lane leaves stay there, and dispatch takes them leaf by leaf.
///
/// What was taken, or None, said, when nothing was. promote has read the epic row's own gates.
pub(super) fn take_epic(r: &Row, rules: &Rules, repeat: bool) -> Option<String> {
    let (project, id) = (r.project.as_str(), r.key.as_str());
    let no = |why: &str| skip(project, &format!("epic {id}{why}"));
    let read = sys::read(&["notes", "board", "--json"], None);
    let Some(board) = json::parse(&read.out).filter(|_| read.ok()) else {
        return no(": notes board --json failed, so its leaves cannot be read");
    };
    let leaves = open_leaves(&board, project, id);
    let decide = decides(&leaves);
    if !decide.is_empty() {
        return no(&format!(
            " waits on the human: open decide row {}",
            decide.join(" ")
        ));
    }
    match chains(project, id, &board) {
        Chains::None => leaves_on(r, rules, &leaves, repeat),
        Chains::Refused => None,
        Chains::Took(plans) => Some(format!(
            "took {project} epic {id}: the chain of {}",
            plans.join(" ")
        )),
    }
}

/// The rows under epic `id` on `project`'s boards that are not done.
fn open_leaves<'a>(board: &'a Value, project: &str, id: &str) -> Vec<&'a Value> {
    board
        .at("rows")
        .items()
        .iter()
        .filter(|l| {
            field(l, "project") == project
                && field(l, "parent") == id
                && *l.at("id") != Value::Null
                && field(l, "state") != "done"
        })
        .collect()
}

/// The `decide(` leaves, which only the human closes.
fn decides<'a>(leaves: &[&'a Value]) -> Vec<&'a str> {
    leaves
        .iter()
        .filter(|l| field(l, "type") == "decide")
        .map(|l| field(l, "id"))
        .collect()
}

enum Chains {
    /// No plan with an open phase names the epic.
    None,
    Refused,
    Took(Vec<String>),
}

/// The plans whose `epic:` line names it and that have an open phase.
fn plans_of(id: &str) -> Vec<String> {
    epicplans::read(&story::Real, &planlinks::plan_dirs())
        .iter()
        .filter(|p| {
            let open = |f: &Value| field(f, "state") == "open";
            field(p, "epic") == id && p.at("phases").items().iter().any(open)
        })
        .map(|p| p.at("file").text())
        .collect()
}

/// A plan queued as its chain, said when it could not be.
fn queue_chain(project: &str, id: &str, f: &str) -> bool {
    let add = [
        "add",
        "--plan",
        f,
        "--project",
        project,
        "--priority",
        "low",
        "--from",
        "auto:epics",
    ];
    let out = sys::queue(&add).env("AGENT_QUEUE_START", "0").run_both();
    // held: its phases filed on their gated board rows, which dispatch pulls as each gate clears
    let took = out.rc == 0 || out.rc == admit::EX_HELD;
    if took {
        let name = base(f);
        sys::logline(&format!(
            "took epic {id} on {project} as the chain of {name}"
        ));
    } else {
        let why = out.out.trim_end_matches('\n');
        say(
            sys::TOOL,
            &format!("epic {id}: could not queue the chain of {f}: {why}"),
        );
    }
    took
}

/// Where each plan of an epic stands: in flight and waiting by file name, to queue by path.
#[derive(Debug, Default, PartialEq)]
struct Standing<'a> {
    flight: Vec<String>,
    queue: Vec<&'a str>,
    wait: Vec<String>,
}

/// An item that names the plan has it in flight; else an approved one no session holds (`orphans`) is to
/// queue, and any other waits on the human.
fn standing<'a>(plans: &'a [String], items: &[Item], orphans: &[Value]) -> Standing<'a> {
    let mut s = Standing::default();
    for f in plans {
        let name = base(f).to_string();
        if items.iter().any(|i| i.names_plan(f)) {
            s.flight.push(name);
        } else if orphans.iter().any(|o| base(field(o, "plan")) == name) {
            s.queue.push(f);
        } else {
            s.wait.push(name);
        }
    }
    s
}

/// What became of the epic's plans (`plans_of`). One whose chain is in the queue, or a
/// phase of which waits on its board row, is in flight; one the human approved whose session is gone is queued as
/// its chain; any other (not approved, or its own session still holds it) holds the epic for the human.
fn chains(project: &str, id: &str, board: &Value) -> Chains {
    let no = |why: &str| {
        skip::<()>(project, &format!("epic {id}{why}"));
        Chains::Refused
    };
    let plans = plans_of(id);
    if plans.is_empty() {
        return Chains::None;
    }
    let active = sys::queue_items(&["list", "--json", "--state", "active"]);
    let (Some(orphans), Some(active)) = (planlinks::orphans(), active) else {
        return no(
            ": the plan ledger, sessions or queue cannot be read, so its plans' chains cannot be",
        );
    };
    let items: Vec<Item> = active
        .iter()
        .chain(&gated_rows(board, BOARD_GATED_RE))
        .map(Item::from_json)
        .collect();
    let Standing {
        mut flight,
        queue,
        wait,
    } = standing(&plans, &items, &orphans);
    if !wait.is_empty() {
        return no(&format!(" waits on the human: its plan {} has no approval on record (agent-queue plan-approved), or the session that approved it is still live", wait.join(" ")));
    }
    let queued = queue.into_iter().filter(|f| queue_chain(project, id, f));
    flight.extend(queued.map(|f| base(f).to_string()));
    if flight.is_empty() {
        return no(": no chain of its plans could be queued");
    }
    Chains::Took(flight)
}

/// Whether the project's stories dispatch at all: it is on, at dev or past it.
fn may_dispatch(r: &Row, rules: &Rules) -> Option<()> {
    let (project, id) = (r.project.as_str(), r.key.as_str());
    let no = |why: &str| skip(project, &format!("epic {id}{why}"));
    let sheets = covered::projects(&r.prof);
    let sheet = sheets.iter().find(|(p, _)| p == project);
    let sheet = sheet.map_or("", |(_, s)| s);
    let ladder = covered::ladder("");
    let ladder: Vec<&str> = ladder.iter().flat_map(|l| l.split_whitespace()).collect();
    let stage = (!ladder.is_empty() && Path::new(sheet).parent().is_some())
        .then(|| covered::stage(sheet, &ladder))
        .flatten();
    let Some(stage) = stage else {
        return no(
            ": its project's stage cannot be read, so whether its stories dispatch cannot be",
        );
    };
    if !covered::dispatchable(stage, &ladder) {
        return no(&format!(": its project is at stage {stage}, before dev, so dispatch starts none of its stories but the stage rollup row and the rows under it, which the board walks take (draft-scope)"));
    }
    if let Some(off) = rules.off(project) {
        return no(&format!(": {off}"));
    }
    Some(())
}

/// A leaf dispatch can take: on the agent board, and no epic.
fn story(l: &Value) -> bool {
    field(l, "owner") == "agent" && !agent_core::rows::is_epic(Some(field(l, "type")))
}

/// The ids of the open stories not yet #requested: those sized l or xl, then those whose kind dispatches.
fn by_size<'a>(leaves: &[&'a Value], kinds: &Kinds) -> (Vec<&'a str>, Vec<&'a str>) {
    let (mut big, mut taggable) = (Vec::new(), Vec::new());
    for l in leaves.iter().filter(|l| story(l)) {
        if field(l, "state") != "open" || *l.at("requested") == Value::Bool(true) {
            continue;
        }
        match field(l, "size").to_ascii_lowercase().as_str() {
            "l" | "xl" => big.push(field(l, "id")),
            _ if kinds.off(field(l, "type")) => {}
            _ => taggable.push(field(l, "id")),
        }
    }
    (big, taggable)
}

/// The leaves on the board. The human's own Start (`repeat`) tags each open s or m one whose kind dispatches
/// #requested, so the promote ranks them first; an l or xl leaf is named as needing a plan.
fn leaves_on(r: &Row, rules: &Rules, leaves: &[&Value], repeat: bool) -> Option<String> {
    let (project, id) = (r.project.as_str(), r.key.as_str());
    let no = |why: &str| skip(project, &format!("epic {id}{why}"));
    if !leaves.iter().any(|l| story(l)) {
        return no(" has nothing to take: no story on the agent board and no plan (lifecycle.md, Writing an epic's stories)");
    }
    may_dispatch(r, rules)?;
    let (big, taggable) = by_size(leaves, &rules.kinds);
    let mut took =
        format!("took {project} epic {id}: its stories dispatch leaf by leaf from the board");
    if repeat {
        for k in &taggable {
            let leaf = Row {
                lane: "agent".into(),
                ..r.clone()
            };
            if leaf.ptask(&["tag", "--add", "requested", k]).is_err() {
                say(
                    sys::TOOL,
                    &format!("epic {id}: could not tag {k} #requested"),
                );
            }
        }
        if !taggable.is_empty() {
            sys::logline(&format!(
                "took epic {id} on {project} on the board: {} tagged #requested",
                taggable.join(" ")
            ));
        }
        took.push_str(&format!(", {} tagged #requested", taggable.len()));
    }
    if !big.is_empty() {
        took.push_str(&format!("; {} need a plan (size l or xl)", big.join(" ")));
    }
    Some(took)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::calls::Script;

    fn v(t: &str) -> Value {
        json::parse(t).unwrap()
    }

    #[test]
    fn an_epics_open_leaves_are_its_own_rows_not_done_and_a_decide_among_them_is_named() {
        let board = v(r#"{"rows":[
            {"id":"a-1","project":"p","parent":"e-1","state":"open","type":"feat"},
            {"id":"a-2","project":"p","parent":"e-1","state":"open","type":"decide"},
            {"id":"a-3","project":"p","parent":"e-1","state":"done","type":"decide"},
            {"id":"a-4","project":"q","parent":"e-1","state":"open","type":"decide"},
            {"id":"a-5","project":"p","parent":"e-2","state":"open","type":"decide"},
            {"id":null,"project":"p","parent":"e-1","state":"open","type":"decide"}]}"#);
        let leaves = open_leaves(&board, "p", "e-1");
        let ids: Vec<&str> = leaves.iter().map(|l| field(l, "id")).collect();
        assert_eq!(ids, ["a-1", "a-2"]);
        assert_eq!(decides(&leaves), ["a-2"]);
    }

    #[test]
    fn a_plan_in_flight_is_left_an_approved_orphan_queues_and_any_other_waits() {
        let plans: Vec<String> = ["fly", "row", "gone", "held"]
            .iter()
            .map(|n| format!("/plans/{n}.md"))
            .collect();
        let items = [
            v(r#"{"slug":"fly-p2","plan":"/plans/fly.md"}"#),
            v(r#"{"slug":"r","task":"Phase 2 of the plan /plans/row.md"}"#),
        ]
        .map(|i| Item::from_json(&i));
        // a plan both in flight and approved with its session gone is never queued twice
        let orphans = [
            v(r#"{"plan":"/plans/gone.md"}"#),
            v(r#"{"plan":"/plans/fly.md"}"#),
        ];
        assert_eq!(
            standing(&plans, &items, &orphans),
            Standing {
                flight: vec!["fly.md".into(), "row.md".into()],
                queue: vec!["/plans/gone.md"],
                wait: vec!["held.md".into()],
            }
        );
    }

    #[test]
    fn a_start_tags_the_small_open_stories_and_names_the_big_ones() {
        let rows = [
            r#"{"id":"s-1","owner":"agent","state":"open","type":"feat","size":"S"}"#,
            r#"{"id":"s-2","owner":"agent","state":"open","type":"feat"}"#,
            r#"{"id":"big","owner":"agent","state":"open","type":"feat","size":"XL"}"#,
            r#"{"id":"off","owner":"agent","state":"open","type":"content","size":"S"}"#,
            r#"{"id":"said","owner":"agent","state":"open","type":"feat","requested":true}"#,
            r#"{"id":"run","owner":"agent","state":"running","type":"feat"}"#,
            r#"{"id":"mine","owner":"human","state":"open","type":"feat"}"#,
            r#"{"id":"sub","owner":"agent","state":"open","type":"epic"}"#,
        ]
        .map(v);
        let leaves: Vec<&Value> = rows.iter().collect();
        let kinds = Kinds::parse(r#"{"content":{"enabled":false}}"#).unwrap();
        assert_eq!(by_size(&leaves, &kinds), (vec!["big"], vec!["s-1", "s-2"]));
    }

    #[test]
    fn a_chain_the_queue_took_or_holds_is_taken_and_a_refused_one_is_not() {
        let took = |rc: i32| {
            let s = Script::new();
            s.on("agent-queue add", rc, "", "").ok("logger", "");
            let took = queue_chain("game", "e-1", "/plans/p.md");
            let asked = s.count(
                "agent-queue add --plan /plans/p.md --project game --priority low --from auto:epics",
            );
            (took, asked)
        };
        assert_eq!(took(0), (true, 1));
        // Held: its phases are filed on gated rows, so a second take would file them twice.
        assert_eq!(took(admit::EX_HELD), (true, 1));
        assert_eq!(took(1), (false, 1));
    }
}
