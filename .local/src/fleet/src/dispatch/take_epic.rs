//! Taking an epic row on by lifecycle.md "Taking an epic on", never as one item: the epic row stays open,
//! and no session holds the whole epic.

use super::covered;
use super::promote::{skip, Row, Rules};
use super::sys;
use crate::call::say;
use crate::json::{self, field, Value};
use crate::links_rules::gated_rows;
use crate::planlinks::{self, BOARD_GATED_RE};
use crate::queue::owners::Item;
use crate::queue::{admit, epicplans, story};
use agent_core::caller::base;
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
    let leaves: Vec<&Value> = board
        .at("rows")
        .items()
        .iter()
        .filter(|l| {
            field(l, "project") == project
                && field(l, "parent") == id
                && *l.at("id") != Value::Null
                && field(l, "state") != "done"
        })
        .collect();
    let decide: Vec<&str> = leaves
        .iter()
        .filter(|l| field(l, "type") == "decide")
        .map(|l| field(l, "id"))
        .collect();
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
    let Some(building) = planlinks::building() else {
        return no(": the plan ledger, sessions or queue cannot be read, so its plans' chains cannot be");
    };
    let (mut flight, mut queue, mut wait) = (Vec::new(), Vec::new(), Vec::new());
    for f in &plans {
        let name = base(f).to_string();
        if items.iter().any(|i| i.names_plan(f)) || building.contains(&name) {
            flight.push(name);
        } else if orphans.iter().any(|o| base(field(o, "plan")) == name) {
            queue.push(f);
        } else {
            wait.push(name);
        }
    }
    if !wait.is_empty() {
        return no(&format!(" waits on the human: its plan {} has no approval in the last {} days (plan-approved.sh), or the session that approved it is still live", wait.join(" "), planlinks::LEDGER_DAYS));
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

/// The leaves on the board. The human's own Start (`repeat`) tags each open s or m one whose kind dispatches
/// #requested, so the promote ranks them first; an l or xl leaf is named as needing a plan.
fn leaves_on(r: &Row, rules: &Rules, leaves: &[&Value], repeat: bool) -> Option<String> {
    let (project, id) = (r.project.as_str(), r.key.as_str());
    let no = |why: &str| skip(project, &format!("epic {id}{why}"));
    let story = |l: &&&Value| field(l, "owner") == "agent" && field(l, "type") != "epic";
    if !leaves.iter().any(|l| story(&l)) {
        return no(" has nothing to take: no story on the agent board and no plan (lifecycle.md, Writing an epic's stories)");
    }
    may_dispatch(r, rules)?;
    let (mut big, mut taggable) = (Vec::new(), Vec::new());
    for l in leaves.iter().filter(story) {
        if field(l, "state") != "open" || *l.at("requested") == Value::Bool(true) {
            continue;
        }
        match field(l, "size").to_ascii_lowercase().as_str() {
            "l" | "xl" => big.push(field(l, "id")),
            _ if rules.kinds.off(field(l, "type")) => {}
            _ => taggable.push(field(l, "id")),
        }
    }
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
