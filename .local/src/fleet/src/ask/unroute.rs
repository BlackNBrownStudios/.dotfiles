//! A cancel of an ask already routed to the human's sheet: the close, then the end of what it stands
//! for, since nobody will do the action for it now: the mark that no close of its row answers it, or,
//! for an ask routed before the row replaced the hold, the hold (ar-8410: hold-age paged 18 such
//! holds on 2026-12-08). Routing itself is route.rs's.

use super::state::{self, Said};
use super::sys::{self, fm_set, Env, Opt};
use super::{learn, route};
use crate::json;
use std::path::Path;

/// `cancel`, from the CLI or the questions panel's drop: close ask `id` as `status` in one locked
/// rewrite that tells the boards (state.rs), and end what one that was routed stood for (`drop_row`,
/// `drop_hold`).
pub fn close(env: &Env, status: &str, id: &str, reason: &[String]) -> Said {
    let f = env.find(id);
    // Read before the write: route_physical's own close finds the ask pending, so routing never
    // drops what it filed.
    let routed = f.as_deref().is_some_and(|f| env.ask(f).routed());
    let said = state::close_ask(&env.root, status, id, reason, env.now())?;
    if let (true, Some(f)) = (routed, f) {
        if env.ask(&f).get("routed_row").is_empty() {
            drop_hold(env, &f);
        } else {
            drop_row(env, &f);
        }
        env.changed();
    }
    Ok(said)
}

/// The ask in `f` was routed to a sheet row and cancelled. Unless the row is closed already (the
/// human did the action), the ask is marked `routed_cancelled:`, so the row's close answers nothing
/// and runs no resume, and fleet-dispatch never poses it again. The row stays on the sheet for the
/// human, and an ask that joined its row keeps waiting on it.
fn drop_row(env: &Env, f: &Path) {
    let ask = env.ask(f);
    let (id, row) = (ask.get("id"), ask.get("routed_row"));
    if !route::row_open(row) {
        return;
    }
    fm_set(f, &[("routed_cancelled", &env.now_iso())]);
    eprintln!("agent-ask: {id} cancelled; the sheet row of ask {row} stays for the human to close, and answers nothing now");
}

/// The routed ask in `f` was cancelled. Unless its hold is free already (the human did the
/// action), the ask is marked `routed_cancelled:` first, so no release answers it `done` or runs
/// its resume (`released`), and fleet-dispatch never poses it again. An ask that joined another's
/// hold leaves that hold alone, but a cancel of the last one releases a hold its own ask's cancel
/// kept. Its own hold `human-<id>` stays, saying so, while something else waits on it: sessions on
/// the ask's blocker, a later ask that joined it, or a hold that cannot be read.
fn drop_hold(env: &Env, f: &Path) {
    let ask = env.ask(f);
    let (id, hold) = (ask.get("id"), ask.get("routed_hold"));
    let rc = route::hold_exit(env, hold);
    if rc == 0 {
        return;
    }
    fm_set(f, &[("routed_cancelled", &env.now_iso())]);
    if hold != format!("human-{id}") {
        let owner = hold.strip_prefix("human-").unwrap_or(hold);
        if let Some(g) = env.find(owner) {
            if !env.ask(&g).get("routed_cancelled").is_empty() {
                drop_hold(env, &g);
            }
        }
        return;
    }
    let why = match (rc, ask.get("blocker")) {
        (1, "") => joiners(env, hold, id),
        (1, b) => format!("the sessions stopped on blocker {b} wait on it"),
        _ => "it could not be read".into(),
    };
    if why.is_empty() {
        release(env, id, hold);
    } else {
        eprintln!("agent-ask: {id} cancelled, but hold {hold} stays: {why}; agent-hold release {hold} once nothing waits on it");
    }
}

/// The other asks routed onto `hold` (open_action_hold) and not cancelled since, as one line
/// naming them, or nothing.
fn joiners(env: &Env, hold: &str, id: &str) -> String {
    let ids: Vec<String> = learn::all(env)
        .iter()
        .filter(|a| a.all("routed_hold").contains(&hold))
        .filter(|a| a.get("id") != id && a.get("routed_cancelled").is_empty())
        .map(|a| a.get("id").to_string())
        .collect();
    if ids.is_empty() {
        String::new()
    } else {
        format!(
            "ask(s) {} joined it and still wait on the action",
            ids.join(" ")
        )
    }
}

/// The open board rows gated `#hold/<hold>`: profile, project, lane and id.
fn gated_rows(board: &json::Value, hold: &str) -> Vec<[String; 4]> {
    let tag = format!("hold/{hold}");
    let s = |r: &json::Value, k: &str| r.at(k).as_str().unwrap_or("").to_string();
    board
        .at("rows")
        .items()
        .iter()
        .filter(|r| s(r, "state") == "open" && r.get("id").is_some_and(|v| *v != json::Value::Null))
        .filter(|r| {
            let tags = [r.get("tags_cased"), r.get("tags")]
                .into_iter()
                .flatten()
                .find(|t| t.truthy());
            tags.is_some_and(|t| t.items().iter().any(|v| v.as_str() == Some(&tag)))
        })
        .map(|r| {
            [
                s(r, "profile"),
                s(r, "project"),
                s(r, "lane"),
                r.at("id").text(),
            ]
        })
        .collect()
}

/// Each open row gated `#hold/<hold>` moves to `#ask/<id>`, the cancelled ask, which no release
/// clears, so the work never starts as if the action were done; then the hold is released. A board
/// that cannot be read, or a row that cannot be moved, keeps the hold and says so.
fn release(env: &Env, id: &str, hold: &str) {
    let read = sys::run(&["notes", "board", "--json"], &Opt::quiet());
    let board =
        json::parse(read.out.trim()).filter(|b| matches!(b.get("rows"), Some(json::Value::Arr(_))));
    let Some(board) = board else {
        eprintln!("agent-ask: {id} cancelled, but the board could not be read to move the rows waiting on {hold}, so it stays: agent-hold release {hold} once they are moved");
        return;
    };
    let (ask_tag, hold_tag) = (format!("ask/{id}"), format!("hold/{hold}"));
    for [prof, p, lane, rid] in gated_rows(&board, hold) {
        let mut w = vec!["notes"];
        if !prof.is_empty() {
            w.extend(["--profile", &prof]);
        }
        w.extend(["ptask", &p]);
        if lane == "agent" {
            w.push("--agent");
        }
        w.extend(["tag", "--add", &ask_tag, "--remove", &hold_tag, &rid]);
        if !sys::run(&w, &Opt::silent()).ok() {
            eprintln!("agent-ask: {id} cancelled, but {p} row {rid} could not move from #hold/{hold} to #ask/{id}, so the hold stays: agent-hold release {hold} once it is moved");
            return;
        }
        eprintln!("agent-ask: {p} row {rid} waited on {hold}, now on the cancelled ask: #ask/{id}");
    }
    let mut w = sys::words(env.ctx.s("AGENT_ASK_HOLD_CMD"));
    w.extend(["release", hold]);
    if sys::run(&w, &Opt::silent()).ok() {
        eprintln!("agent-ask: released {hold}: ask {id} was cancelled, so nobody does the action");
    } else {
        eprintln!("agent-ask: {id} cancelled, but hold {hold} could not be released: agent-hold release {hold}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_open_rows_tagged_with_the_hold_move() {
        let board = json::parse(concat!(
            r#"{"rows":["#,
            r#"{"state":"open","id":"ar-1","project":"agent-runtime","lane":"agent","tags":["hold/human-X"]},"#,
            r#"{"state":"done","id":"ar-2","project":"agent-runtime","tags":["hold/human-X"]},"#,
            r#"{"state":"open","id":null,"project":"p","tags":["hold/human-X"]},"#,
            r#"{"state":"open","id":"hc-3","project":"home","profile":"home","tags_cased":["Hold/Other"],"tags":["hold/human-X"]},"#,
            r#"{"state":"open","id":"hc-4","project":"home","tags_cased":null,"tags":["hold/human-X"]}"#,
            r#"]}"#
        ))
        .unwrap();
        let rows = gated_rows(&board, "human-X");
        let ids: Vec<&str> = rows.iter().map(|r| r[3].as_str()).collect();
        assert_eq!(
            ids,
            ["ar-1", "hc-4"],
            "tags_cased wins over tags when set, as jq's // does"
        );
        assert_eq!(rows[0][2], "agent");
    }
}
