//! Shared ownership and landed-epic rules for dispatch and bench.

use crate::queue::owners::Item;
use fleet_base::call::{emit, need, Call};
use fleet_base::ere::Ere;
use fleet_base::json::{self, Value};
use std::collections::BTreeMap;

/// A row field as jq's `. // ""` reads it, joined by `sep` when it is an array.
pub(crate) fn joined(v: &Value, sep: &str) -> String {
    match v {
        Value::Arr(a) => a.iter().map(Value::text).collect::<Vec<_>>().join(sep),
        v if v.truthy() => v.text(),
        _ => String::new(),
    }
}

/// The open rows of a `notes board --json` feed.
pub(crate) fn open_rows(board: &Value) -> impl Iterator<Item = &Value> {
    board
        .at("rows")
        .items()
        .iter()
        .filter(|r| r.at("state").as_str() == Some("open"))
}

/// The gated rows of a board: each open board row with a gate tag (`gated_re`, BOARD_GATED_RE),
/// shaped as a queue item (`{slug: <row id>, task: <its brief>}`). agent-queue add --plan files a
/// phase whose wait is not met on its row, its brief naming the plan, so the row holds that phase as
/// a queued item did (ar-3121).
pub fn gated_rows(board: &Value, gated_re: &str) -> Vec<Value> {
    let gated = Ere::new(gated_re);
    open_rows(board)
        .filter(|r| {
            r.at("tags")
                .items()
                .iter()
                .any(|t| t.as_str().is_some_and(|t| gated.is_match(t)))
        })
        .map(|r| {
            Value::obj(vec![
                ("slug", r.at("id").clone()),
                ("task", Value::Str(joined(r.at("details"), "\n"))),
            ])
        })
        .collect()
}

/// The words that open a whole-plan row's brief, before the plan's path.
pub(crate) const LEAD: &str = "Run the open phases of the approved plan ";

/// The plan named by a whole-plan row's brief, on one line and with the shortest path.
pub fn row_plan(details: &str) -> Option<&str> {
    details.match_indices(LEAD).find_map(|(k, _)| {
        let rest = details[k + LEAD.len()..].strip_prefix('/')?;
        let (at, _) = rest.match_indices(".md in order").find(|(i, _)| *i > 0)?;
        let p = &details[k + LEAD.len()..k + LEAD.len() + 1 + at + 3];
        (!p.contains('\n')).then_some(p)
    })
}

fn details(row: &Value, sep: &str) -> String {
    match row.or("details", &Value::Null) {
        Value::Arr(a) => a
            .iter()
            .map(|v| {
                if v == &Value::Null {
                    String::new()
                } else {
                    v.text()
                }
            })
            .collect::<Vec<_>>()
            .join(sep),
        Value::Null => String::new(),
        v => v.text(),
    }
}

pub fn row_key(row: &Value) -> String {
    let id = if row.at("id").truthy() {
        row.at("id").text()
    } else {
        row.or("text", &Value::Str(String::new()))
            .text()
            .to_ascii_lowercase()
    };
    format!("{}:{id}", row.at("project").text())
}

/// An item's owner must match for its row, but its takes and whole-plan ownership span owners.
pub fn row_owned(row: &Value, items: &[Value]) -> bool {
    let key = row_key(row);
    let brief = details(row, " ");
    let plan = row_plan(&brief);
    items.iter().any(|item| {
        let named = if item.at("row").truthy() {
            item.at("row").text()
        } else {
            item.at("from")
                .as_str()
                .and_then(|s| s.strip_prefix("board:"))
                .unwrap_or("")
                .to_string()
        };
        let owner = item.or("owner", &Value::Str("agent".into())).clone();
        let taken = match item.at("takes") {
            Value::Arr(a) => a.iter().any(|v| v.as_str() == Some(&key)),
            v => v.text().split(' ').any(|s| s == key),
        };
        (owner == *row.at("owner") && named == key)
            || taken
            || plan.is_some_and(|p| Item::from_json(item).names_plan(p))
    })
}

/// One epic per id, taking its home rollup's metadata and the sum of every rollup's done leaves.
pub fn landed_epics(projects: &Value, board: &Value, map: &Value) -> Vec<Value> {
    let mut homes = BTreeMap::new();
    if let Value::Obj(trackers) = map.at("trackers") {
        for (name, tracker) in trackers.iter().rev() {
            if let Some(code) = tracker.at("code").as_str() {
                homes.insert(code, name.as_str());
            }
        }
    }
    let mut kids: BTreeMap<&str, Vec<&Value>> = BTreeMap::new();
    for row in board.at("rows").items() {
        for tag in row.at("tags").items() {
            if let Some(id) = tag.as_str().and_then(|t| t.strip_prefix("of/")) {
                kids.entry(id).or_default().push(row.at("project"));
            }
        }
    }
    let mut groups: BTreeMap<&str, Vec<(&Value, &Value, bool)>> = BTreeMap::new();
    for project in projects.items() {
        for epic in project.at("epics").items() {
            let Some(id) = epic.at("id").as_str() else {
                continue;
            };
            let ok = epic.at("open").as_f64() == Some(0.0)
                && json::cmp(epic.at("done"), &Value::Num(0.0)).is_gt()
                && epic.at("standing") != &Value::Bool(true)
                && epic.at("parked") != &Value::Bool(true)
                && kids
                    .get(id)
                    .is_none_or(|ps| ps.iter().all(|p| **p == *project.at("name")));
            groups.entry(id).or_default().push((epic, project, ok));
        }
    }
    groups
        .into_iter()
        .filter_map(|(id, rows)| pick_epic(id, &rows, &homes))
        .collect()
}

fn pick_epic(
    id: &str,
    rows: &[(&Value, &Value, bool)],
    homes: &BTreeMap<&str, &str>,
) -> Option<Value> {
    let code = id
        .rsplit_once('-')
        .filter(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        .map_or(id, |(c, _)| c);
    let home = homes.get(code).copied();
    let is_home = |p: &Value| p.at("name").as_str() == home;
    if !rows.iter().any(|(_, _, ok)| *ok)
        || !rows
            .iter()
            .all(|(e, p, ok)| !is_home(p) || *ok || e.at("childless") == &Value::Bool(true))
    {
        return None;
    }
    let (epic, project, _) = rows
        .iter()
        .find(|(_, p, _)| is_home(p))
        .or_else(|| rows.iter().find(|(_, _, ok)| *ok))?;
    let done = rows
        .iter()
        .map(|(e, _, _)| e.at("done").as_f64().unwrap_or(0.0))
        .sum();
    let mut out = (*epic).clone();
    out.put("done", Value::Num(done));
    out.put("project", project.at("name").clone());
    out.put(
        "profile",
        project.or("profile", &Value::Str(String::new())).clone(),
    );
    out.put("automation", project.at("automation").clone());
    Some(out)
}

fn read(path: &str) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    json::parse(text.trim()).ok_or_else(|| format!("{path}: not JSON"))
}

fn items(path: &str) -> Result<Vec<Value>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let mut vals = Vec::new();
    for value in json::stream(&text) {
        let (v, _) = value.map_err(|e| format!("{path}: {e}"))?;
        match v {
            Value::Arr(a) => vals.extend(a),
            v => vals.push(v),
        }
    }
    Ok(vals)
}

/// What owns a started row: an item, else the gated phase rows of its plan, by id.
#[derive(Debug, PartialEq)]
pub enum Started {
    Item,
    Gated(Vec<String>),
}

/// The owner of a started row by the orphan pass's own rule (row_owned, ar-6517), so row-state never
/// says settle of a row the orphan pass leaves alone (ar-9104); None when nothing owns it.
pub fn started_owner(row: &Value, items: &[Value], gated: &[Value]) -> Option<Started> {
    if row_owned(row, items) {
        return Some(Started::Item);
    }
    let ids: Vec<String> = gated
        .iter()
        .filter(|g| row_owned(row, std::slice::from_ref(g)))
        .map(|g| g.at("slug").text())
        .collect();
    (!ids.is_empty()).then_some(Started::Gated(ids))
}

/// row-owners --items FILE [--gated FILE] --form FORM; board feed on stdin.
fn owners_op(c: &Call) -> Result<i32, String> {
    let own = items(need(c, "--items")?)?;
    let gated = c
        .flag("--gated")
        .map(items)
        .transpose()?
        .unwrap_or_default();
    let form = need(c, "--form")?;
    if !["orphan-ids", "owned-indices"].contains(&form) {
        return Err(format!("row-owners: unknown form {form}"));
    }
    let board = stdin(c)?;
    if !matches!(board.at("rows"), Value::Arr(_)) {
        return Err("row-owners: board has no rows array".into());
    }
    let all: Vec<_> = own.iter().chain(&gated).cloned().collect();
    let mut result = Vec::new();
    for (n, row) in board.at("rows").items().iter().enumerate() {
        let doing = row.at("state").as_str() == Some("doing");
        let agent = row.at("owner").as_str() == Some("agent");
        let owned = row_owned(row, &all);
        match form {
            "orphan-ids" if doing && agent && !owned => result.push(Value::Str(format!(
                "{}:{}",
                row.at("project").text(),
                row.at("id").text()
            ))),
            "owned-indices" if doing && owned => result.push(Value::Num(n as f64)),
            "orphan-ids" | "owned-indices" => (),
            _ => return Err(format!("row-owners: unknown form {form}")),
        }
    }
    let output = if form == "owned-indices" && own == [Value::Null] {
        Value::Null
    } else {
        Value::Arr(result)
    };
    emit(output.to_json());
    Ok(0)
}

/// landed-epics --board FILE --map FILE; project rollups on stdin, landed records as an array.
fn epics_op(c: &Call) -> Result<i32, String> {
    let board = read(need(c, "--board")?)?;
    let map = read(need(c, "--map")?).unwrap_or(Value::Null);
    let projects = stdin(c)?;
    epic_inputs(&projects, &board)?;
    emit(Value::Arr(landed_epics(&projects, &board, &map)).to_json());
    Ok(0)
}

fn epic_inputs(projects: &Value, board: &Value) -> Result<(), String> {
    if !matches!(projects, Value::Arr(_)) {
        return Err("landed-epics: projects is not an array".into());
    }
    if !matches!(board.at("rows"), Value::Arr(_)) {
        return Err("landed-epics: board has no rows array".into());
    }
    Ok(())
}

fn stdin(c: &Call) -> Result<Value, String> {
    let raw = c.stdin_text()?;
    json::parse(raw.trim()).ok_or_else(|| format!("{}: stdin is not JSON", c.op))
}

/// The shared store door, called by bench and dispatch without a subprocess between them.
pub fn op(c: &Call) -> Option<Result<i32, String>> {
    type Run = fn(&Call) -> Result<i32, String>;
    let (known, run): (&[&str], Run) = match c.op.as_str() {
        "row-owners" => (&["--items", "--gated", "--form"], owners_op),
        "landed-epics" => (&["--board", "--map"], epics_op),
        _ => return None,
    };
    Some(c.refuse_unless(|k| known.contains(&k)).and_then(|()| {
        if let Some(w) = c.words.first() {
            return Err(format!("{}: no word {w}", c.op));
        }
        run(c)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn j(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    #[test]
    fn unread_rollups_or_board_rows_fail_instead_of_reporting_no_epics() {
        let empty = j("[]");
        let board = j(r#"{"rows":[]}"#);
        assert!(epic_inputs(&empty, &board).is_ok());
        for bad in [Value::Null, j("{}"), j(r#"{"rows":null}"#)] {
            assert!(epic_inputs(&bad, &board).is_err());
            assert!(epic_inputs(&empty, &bad).is_err());
        }
    }

    #[test]
    fn null_detail_cells_join_as_empty_text_when_a_plan_path_spans_cells() {
        let row = j(
            r#"{"project":"game","id":"gm-1","owner":"agent","details":["Run the open phases of the approved plan /p",null,".md in order"]}"#,
        );
        assert!(row_owned(&row, &[j(r#"{"plan":"/cache/p  .md"}"#)]));
        assert!(!row_owned(&row, &[j(r#"{"plan":"/cache/p null .md"}"#)]));
    }

    #[test]
    fn item_inputs_accept_arrays_or_lines_and_refuse_broken_json_or_missing_files() {
        let s = fleet_base::test_util::Scratch::new("links-inputs");
        let file = s.0.join("items");
        let path = file.to_str().unwrap();
        fleet_base::test_util::write(&file, "{\"slug\":\"one\"}\n{\"slug\":\"two\"}\n");
        let lines = items(path).unwrap();
        fleet_base::test_util::write(&file, "[{\"slug\":\"one\"},{\"slug\":\"two\"}]");
        assert_eq!(items(path).unwrap(), lines);
        fleet_base::test_util::write(&file, "{\"slug\":\"one\"}\n{");
        assert!(items(path).is_err());
        assert!(items(s.0.join("absent").to_str().unwrap()).is_err());
    }

    #[test]
    fn started_owner_prefers_items_and_lists_every_gated_owner() {
        let row = j(
            r#"{"project":"game","id":"gm-1","owner":"agent","details":"Run the open phases of the approved plan /p.md in order"}"#,
        );
        let gated = vec![
            j(r#"{"slug":"gm-2","task":"Phase 1 of /p.md"}"#),
            j(r#"{"slug":"gm-3","task":"Phase 2 of /p.md"}"#),
        ];
        let owners = Started::Gated(vec!["gm-2".into(), "gm-3".into()]);
        assert_eq!(started_owner(&row, &[], &gated), Some(owners));
        let item = [j(r#"{"row":"game:gm-1"}"#)];
        assert_eq!(started_owner(&row, &item, &gated), Some(Started::Item));
        // NEGATIVE CONTROL: nothing names the row or its plan
        assert_eq!(started_owner(&row, &[], &[]), None);
    }

    #[test]
    fn rows_use_owner_for_direct_claims_but_not_takes() {
        let row = j(r#"{"project":"game","id":"gm-1","owner":"human"}"#);
        for item in [
            r#"{"row":"game:gm-1","owner":"human"}"#,
            r#"{"from":"board:game:gm-1","owner":"human"}"#,
            r#"{"takes":"game:gm-2 game:gm-1"}"#,
            r#"{"takes":["game:gm-1"]}"#,
        ] {
            assert!(row_owned(&row, &[j(item)]), "{item}");
        }
        for item in [
            r#"{"row":"game:gm-1"}"#,
            r#"{"row":"game:gm-2","from":"board:game:gm-1","owner":"human"}"#,
            r#"{"takes":"game:gm-10"}"#,
            r#"{"takes":["game:gm-10"]}"#,
        ] {
            assert!(!row_owned(&row, &[j(item)]), "{item}");
        }
    }

    #[test]
    fn rows_without_ids_use_ascii_lowercase_text_and_items_default_to_agent() {
        let row = j(r#"{"project":"game","text":"My ROW","owner":"agent"}"#);
        assert!(row_owned(&row, &[j(r#"{"from":"board:game:my row"}"#)]));
        assert!(!row_owned(&row, &[j(r#"{"from":"board:game:My ROW"}"#)]));
        assert!(row_owned(
            &row,
            &[j(r#"{"row":false,"from":"board:game:my row"}"#)]
        ));
        assert!(!row_owned(
            &row,
            &[j(r#"{"row":"","from":"board:game:my row"}"#)]
        ));
    }

    #[test]
    fn whole_plan_rows_are_owned_by_named_plans_and_gated_briefs_but_not_replays() {
        let row = j(
            r#"{"project":"game","id":"gm-1","owner":"agent","details":["Run the open phases of the approved plan /plans/p.md in order"]}"#,
        );
        for item in [
            r#"{"plan":"/cache/p.md"}"#,
            r#"{"slug":"gm-2","task":"Phase 1 of /plans/p.md: work"}"#,
            r#"{"from":"canary","plan":"/plans/p.md"}"#,
        ] {
            assert!(row_owned(&row, &[j(item)]), "{item}");
        }
        for item in [
            r#"{"from":"canary","task":"Phase 1 of /plans/p.md: work"}"#,
            r#"{"plan":"/plans/p2.md"}"#,
        ] {
            assert!(!row_owned(&row, &[j(item)]), "{item}");
        }
        assert_eq!(
            row_plan("Run the open phases of the approved plan /p\n.md in order"),
            None
        );
    }

    #[test]
    fn an_epic_uses_its_home_metadata_and_sums_done_across_rollups() {
        let projects = j(r#"[
          {"name":"other","profile":"other-p","epics":[{"id":"gm-1","open":0,"done":2,"title":"elsewhere"}]},
          {"name":"game","profile":"home-p","automation":false,"epics":[{"id":"gm-1","open":0,"done":3,"title":"home"}]}]"#);
        let map = j(r#"{"trackers":{"game":{"code":"gm"}}}"#);
        assert_eq!(
            landed_epics(&projects, &j(r#"{"rows":[]}"#), &map),
            vec![j(
                r#"{"id":"gm-1","open":0,"done":5,"title":"home","project":"game","profile":"home-p","automation":false}"#
            )]
        );
    }

    #[test]
    fn open_children_elsewhere_and_standing_epics_hold_verification() {
        let projects = j(
            r#"[{"name":"game","epics":[{"id":"gm-1","open":0,"done":1},{"id":"gm-2","open":0,"done":1,"standing":true},{"id":"gm-3","open":1,"done":1},{"id":"gm-4","open":0,"done":0}]}]"#,
        );
        let map = j(r#"{"trackers":{"game":{"code":"gm"}}}"#);
        let board = j(r#"{"rows":[{"project":"other","tags":["of/gm-1"]}]}"#);
        assert!(landed_epics(&projects, &board, &map).is_empty());
        let out = landed_epics(
            &projects,
            &j(r#"{"rows":[{"project":"game","tags":["of/gm-1"]}]}"#),
            &map,
        );
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].at("id").as_str(), Some("gm-1"));
    }

    #[test]
    fn a_parked_epic_with_every_leaf_landed_gets_no_verify() {
        let projects = j(
            r#"[{"name":"game","epics":[{"id":"gm-1","open":0,"done":1,"parked":true},{"id":"gm-2","open":0,"done":1,"parked":false}]}]"#,
        );
        let map = j(r#"{"trackers":{"game":{"code":"gm"}}}"#);
        let out = landed_epics(&projects, &j(r#"{"rows":[]}"#), &map);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].at("id").as_str(), Some("gm-2"));
    }

    #[test]
    fn a_childless_home_can_supply_metadata_but_a_home_with_open_leaves_holds() {
        let mut projects = j(
            r#"[{"name":"other","epics":[{"id":"gm-1","open":0,"done":2}]},{"name":"game","epics":[{"id":"gm-1","open":0,"done":0,"childless":true}]}]"#,
        );
        let map = j(r#"{"trackers":{"game":{"code":"gm"},"later":{"code":"gm"}}}"#);
        let board = j(r#"{"rows":[]}"#);
        let out = landed_epics(&projects, &board, &map);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].at("project").as_str(), Some("game"));
        if let Value::Arr(ps) = &mut projects {
            ps[1].put("epics", j(r#"[{"id":"gm-1","open":1,"done":0}]"#));
        }
        assert!(landed_epics(&projects, &board, &map).is_empty());
    }

    #[test]
    fn unknown_home_picks_first_passing_rollup_and_epics_are_sorted_by_id() {
        let projects = j(
            r#"[{"name":"b","epics":[{"id":"gm-2","open":0,"done":1},{"id":"gm-1","open":1,"done":1}]},{"name":"a","epics":[{"id":"gm-1","open":0,"done":2}]}]"#,
        );
        let out = landed_epics(&projects, &j(r#"{"rows":[]}"#), &Value::Null);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].at("id").as_str(), Some("gm-1"));
        assert_eq!(out[0].at("project").as_str(), Some("a"));
        assert_eq!(out[0].at("done").as_f64(), Some(3.0));
        assert_eq!(out[1].at("id").as_str(), Some("gm-2"));
    }
}
