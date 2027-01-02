//! fleet-sessions' fact reads that call nothing back into the pass: the pending asks and which of
//! them a session owns, holds or was handed (`pending_asks`, `asks_for`, `item_asks`, `held_asks`,
//! `handed_asks`, `parked_of`), the pane reads (`heavy_panes`, `restored_panes`, `quiet_before`,
//! `parked_lines` with `park_pane_gone`, `vacated_lines`) and the stores' roots (`store_tops`). The CI health
//! reads (`main_state`, `pr_stuck`) are health.rs's, over the one streak rule in src/streaks.rs.

use crate::acct::park::sys::tmux_read;
use agent_core::parked::{self, Parked};
pub(super) use fleet_base::json::values;
use fleet_base::json::Value;
use fleet_base::text::records;
use fleet_store::queue::owners::Item;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::process::{Command, Stdio};

fn joined(set: BTreeSet<String>) -> String {
    set.into_iter().map(|s| s + "\n").collect()
}

// --- asks ---------------------------------------------------------------------------------

/// The pending asks under `root`, one `<claude session>\t<ask id>\t<parked_until>\t<task>\t<about_pr>` line per owner
/// line (a blocker ask names every session it stops), by path; agent-core `asks::pending_all` owns
/// what pending and parked mean. A parked ask still holds its session: it waits on the human's later step, so the session
/// is NEEDS with a reason that says parked, which the shepherd neither escalates nor nudges (ar-7872:
/// with parked asks dropped, the 11-29 parks moved three sessions with work left to STALLED). The third column is `parked_until` while the ask is parked, else empty; the fourth the queue item it was filed for, the fifth the PR it is about, each else empty.
/// None when the store is there but cannot be read: collect marks its pass blind (tick keeps every
/// last cell, as for a failed panel read) rather than drop every NEEDS. No store is no asks.
pub fn pending_asks(root: &Path, now: u64) -> Option<String> {
    match fs::read_dir(root) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Some(String::new()),
        Err(_) => return None,
        Ok(_) => {}
    }
    let mut out = String::new();
    for ask in agent_core::asks::pending_all(root, now) {
        for sid in &ask.sessions {
            out.push_str(&format!(
                "{sid}\t{}\t{}\t{}\t{}\n",
                ask.id, ask.parked_until, ask.task, ask.about_pr
            ));
        }
    }
    Some(out)
}

/// The ids of the pending asks `sid` owns, one per line. Only the asking session owns an ask. The
/// tmux session name is not a fallback: every window in it and every later session that reuses the
/// name share it, and a 10-24 ask held a 10-28 session open that way. An ask with no owner blocks
/// nobody; the state document still lists it under `asks`.
pub fn asks_for(pending: &str, sid: &str) -> String {
    if sid.is_empty() {
        return String::new();
    }
    records(pending)
        .filter_map(|l| {
            let mut c = l.split('\t');
            (c.next() == Some(sid)).then(|| format!("{}\n", c.next().unwrap_or("")))
        })
        .collect()
}

/// How many of `ids` (comma-separated) the pending asks read as parked.
pub fn parked_of(pending: &str, ids: &str) -> usize {
    if ids.is_empty() {
        return 0;
    }
    let want = format!(",{ids},");
    let mut seen = HashSet::new();
    records(pending)
        .filter(|l| {
            let c: Vec<&str> = l.split('\t').collect();
            let (id, until) = (
                c.get(1).copied().unwrap_or(""),
                c.get(2).copied().unwrap_or(""),
            );
            !until.is_empty() && want.contains(&format!(",{id},")) && seen.insert(id.to_string())
        })
        .count()
}

/// The asks a live item took over from session `me` (ar-764), one id per line, from `qheld`'s
/// `<ask id>\t<the holding item's sessions>` lines: every held ask but one `me` joined after its
/// poster (a later claude_session line, agent-ask attach_session) without running the holding item.
/// That joiner still waits on it: 2026-12-02 razer ucp-3993 joined Qk1a5F, a queued home-config
/// item held it, and the session read STALLED 4.5h on a pending ask (ar-5878). A sibling's or an
/// earlier run's ask (item_asks), or a row with no id, hands over.
pub fn handed_asks(pending: &str, qheld: &str, me: &str) -> String {
    let mut seen: HashMap<&str, usize> = HashMap::new();
    let mut joiner = HashSet::new();
    for l in records(pending) {
        let mut c = l.split('\t');
        let (owner, id) = (c.next().unwrap_or(""), c.next().unwrap_or(""));
        if id.is_empty() {
            continue;
        }
        let n = seen.entry(id).or_default();
        *n += 1;
        if !me.is_empty() && owner == me && *n > 1 {
            joiner.insert(id);
        }
    }
    let mut out = BTreeSet::new();
    for l in records(qheld) {
        let mut c = l.split('\t');
        let (id, sessions) = (c.next().unwrap_or(""), c.next().unwrap_or(""));
        let ran = sessions.split_whitespace().any(|s| s == me);
        if !id.is_empty() && (ran || !joiner.contains(id)) {
            out.insert(id.to_string());
        }
    }
    joined(out)
}

/// The comma list of slugs item_of's answer joins to the session when it is one of `kinds`
/// (`own:a,b moved on ...` gives `a,b`), else None.
fn own_list(rel: &str, kinds: &[&str]) -> Option<String> {
    let (kind, rest) = rel.split_once(':')?;
    kinds
        .contains(&kind)
        .then(|| rest.split(' ').next().unwrap_or("").to_string())
}

/// How many of `ids` a session outside the item filed, the parked ones left to parked_of: none of an ask's
/// sessions is `me` or a run of an item running here (`rel`, `own:`). Only its asker can drop or reroute
/// such an ask, so this session is not nudged about it (needs_nudge, ar-13235).
pub fn outside_of(pending: &str, items: &str, rel: &str, me: &str, ids: &[String]) -> usize {
    let own = own_list(rel, &["own"]).unwrap_or_default();
    let items = values(items);
    let mut runs: HashSet<&str> = owned(&items, &own)
        .flat_map(|i| i.at("sessions").as_str().unwrap_or("").split(' '))
        .collect();
    runs.insert(me);
    let lines: Vec<Vec<&str>> = records(pending).map(|l| l.split('\t').collect()).collect();
    ids.iter()
        .filter(|id| {
            let mut asked = lines
                .iter()
                .filter(|c| c.get(1) == Some(&id.as_str()))
                .peekable();
            asked.peek().is_some()
                && asked.all(|c| !runs.contains(c[0]) && c.get(2).is_none_or(|u| u.is_empty()))
        })
        .count()
}

/// The live items (JSON lines) whose slug is in `own` (`a,b`).
fn owned<'a>(items: &'a [Value], own: &'a str) -> impl Iterator<Item = &'a Value> {
    items.iter().filter(move |i| {
        i.at("slug")
            .as_str()
            .is_some_and(|s| own.split(',').any(|o| o == s))
    })
}

/// The pending asks an item running here (`own:`) holds through an
/// `ask:<id>[=<option>]` tag, one id per line. They are this session's to wait on, whoever posted
/// them: the qheld hand-over (ar-764) takes such an ask from its poster, and gave it to nobody, so
/// the holder read STALLED (ar-5878: agent-39, OtPvmy, 9h).
pub fn held_asks(pending: &str, items: &str, rel: &str) -> String {
    let Some(own) = own_list(rel, &["own"]) else {
        return String::new();
    };
    let open: HashSet<&str> = records(pending)
        .filter_map(|l| l.split('\t').nth(1).filter(|id| !id.is_empty()))
        .collect();
    let items = values(items);
    let mut out = BTreeSet::new();
    for item in owned(&items, &own) {
        let tags = item.at("tags").as_str().unwrap_or("");
        for tag in tags.split_whitespace() {
            let Some(id) = fleet_store::queue::gatetag::ask_id(tag) else {
                continue;
            };
            let id = id.as_str();
            if open.contains(id) {
                out.insert(id.to_string());
            }
        }
    }
    joined(out)
}

/// The pending asks that hold an item running here, one id per line: each one filed for it (`task`) or about
/// its PR (`about_pr`) by a session that never ran it, live or not (ar-13235: #8053 waited on XQIhlH, asked by such a session, and
/// its own session read STALLED and was nudged to land it), and each one its earlier sessions filed (its
/// `sessions:`, in order, before `me`), skipping a session a panel row shows live: it owns its ask
/// (ar-4650). `rel` is item_of's answer (`own:`), `panel` the agent-panel rows (JSON lines).
pub fn item_asks(pending: &str, items: &str, rel: &str, me: &str, panel: &str) -> String {
    let Some(own) = own_list(rel, &["own"]) else {
        return String::new();
    };
    let live: HashSet<String> = values(panel)
        .iter()
        .map(|r| r.at("session_id"))
        .filter(|v| v.truthy())
        .map(Value::text)
        .collect();
    let items = values(items);
    let mut sib = BTreeSet::new();
    let mut out = String::new();
    for item in owned(&items, &own) {
        let list: Vec<&str> = item
            .at("sessions")
            .as_str()
            .unwrap_or("")
            .split(' ')
            .filter(|s| !s.is_empty())
            .collect();
        let rec = Item::from_json(item);
        // An ask's first line names its poster; a run of the item keeps the sessions: rule below.
        let mut seen = HashSet::new();
        for l in records(pending) {
            let c: Vec<&str> = l.split('\t').collect();
            let id = c.get(1).copied().unwrap_or("");
            let first = seen.insert(id);
            let cell = |n: usize| c.get(n).copied().unwrap_or("");
            let (task, pr) = (cell(3), cell(4).to_ascii_lowercase());
            let filed = !task.is_empty() && task == rec.slug;
            let about = !pr.is_empty() && rec.owns_pr(&pr, true, false);
            if first && (filed || about) && !list.contains(&c[0]) {
                out.push_str(&format!("{id}\n"));
            }
        }
        let before = list.iter().position(|s| *s == me).unwrap_or(list.len());
        sib.extend(
            list[..before]
                .iter()
                .filter(|s| !live.contains(**s))
                .map(|s| s.to_string()),
        );
    }
    out.extend(sib.iter().map(|s| asks_for(pending, s)));
    out
}

/// `<slug>=<ask id>` of each item running here (`own:`) that waits on one of `ids`, the session's own
/// pending asks: the ask filed for it (`task`), else the one its `ask:` names, else one with no task
/// that one of its runs posted. It is the pairing fleet-dispatch settle.sh `item_ask` reads when the session ends,
/// which holds the item on that ask, so a window may close on it. An ask filed for another item pairs with none
/// here: reap would end this item as failed.
pub fn asks_waited(pending: &str, items: &str, rel: &str, ids: &[String]) -> Vec<String> {
    let Some(own) = own_list(rel, &["own"]) else {
        return Vec::new();
    };
    // (id, poster, task), the poster being an ask's first owner line.
    let mut seen = HashSet::new();
    let asks: Vec<(&str, &str, &str)> = records(pending)
        .filter_map(|l| {
            let c: Vec<&str> = l.split('\t').collect();
            let id = c.get(1).copied().filter(|id| seen.insert(*id))?;
            Some((id, c[0], c.get(3).copied().unwrap_or("")))
        })
        .filter(|(id, ..)| ids.iter().any(|i| i == id))
        .collect();
    let items = values(items);
    owned(&items, &own)
        .filter_map(|item| {
            let slug = item.at("slug").as_str()?;
            let named = item.at("ask").as_str().unwrap_or("");
            let runs = item.at("sessions").as_str().unwrap_or("");
            let id = asks
                .iter()
                .find(|(_, _, task)| *task == slug)
                .or_else(|| asks.iter().find(|(id, ..)| *id == named))
                .or_else(|| {
                    asks.iter().find(|(_, by, task)| {
                        task.is_empty() && runs.split_whitespace().any(|s| s == *by)
                    })
                })?
                .0;
            Some(format!("{slug}={id}"))
        })
        .collect()
}

// --- panes --------------------------------------------------------------------------------

/// The panes (`<server>/<pane id>`, agent-panel's `.pane`) holding a heavy process, one per line,
/// from the PANE column (the 8th) of `assess`'s table, the one after its `PID ` header up to the
/// first blank line. Keyed on the pane, not the tmux session: one session's windows are separate
/// agents, and a build in one is not work in the others (ar-290).
pub fn heavy_panes(assess: &str) -> String {
    // Whatever its exit: fleet-assess's table is its answer, as the bash piped it on regardless.
    let table = fleet_base::output(
        Command::new(assess)
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    )
    .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
    .unwrap_or_default();
    let mut out = BTreeSet::new();
    let mut on = false;
    for l in table.split('\n') {
        let f: Vec<&str> = l.split_whitespace().collect();
        if on && f.is_empty() {
            break;
        }
        if on {
            if let Some(p) = f.get(7).filter(|p| **p != "-") {
                out.insert(p.to_string());
            }
        }
        on |= l.starts_with("PID ");
    }
    joined(out)
}

/// `<server>/<pane id> <epoch>` of each pane fleet-dispatch restore reopened, the epoch its
/// `@fleet_restored` option holds (when its server was last seen alive), one per line, one tmux
/// call per server the local panel rows name. The option dies with the pane, so a later hand
/// resume of the same conversation is a new pane without it.
pub fn restored_panes(panel: &str) -> String {
    let servers: BTreeSet<String> = values(panel)
        .iter()
        .filter(|r| r.or("host", &Value::Str(String::new())).text().is_empty())
        .filter_map(|r| {
            r.at("pane")
                .as_str()
                .and_then(|p| p.split_once('/'))
                .map(|(s, _)| s.to_string())
        })
        .filter(|s| !s.is_empty())
        .collect();
    let mut out = String::new();
    for srv in servers {
        let fmt = [
            "list-panes",
            "-a",
            "-f",
            "#{@fleet_restored}",
            "-F",
            "#{pane_id} #{@fleet_restored}",
        ];
        for l in records(&tmux_read(&srv, &fmt).unwrap_or_default()) {
            out.push_str(&format!("{srv}/{l}\n"));
        }
    }
    out
}

/// quiet_before_min: the minutes a restored pane's conversation had been quiet when its server was
/// last seen alive (its last entry, `since`, to its `@fleet_restored` epoch), or `-` for a remote
/// row (`host` other than `-`) or a pane restore did not reopen. close.rs adds it to the age: the
/// pane's claude is new, its conversation is not (ar-4141).
pub fn quiet_before(restored: &str, host: &str, pane: &str, since: &str) -> String {
    let since: f64 = since.parse().unwrap_or(0.0);
    if host != "-" || since.is_nan() || since <= 0.0 {
        return "-".into();
    }
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    records(restored)
        .map(|l| l.split_whitespace())
        .filter_map(|mut f| Some((f.next()?, f.next()?)))
        .find(|(p, at)| *p == pane && digits(at))
        .and_then(|(_, at)| at.parse::<f64>().ok())
        .map_or("-".into(), |at| {
            (((at - since) / 60.0).trunc().max(0.0) as i64).to_string()
        })
}

/// Whether a park ledger's tmux server answers and its pane is gone, or sits in a session created
/// after the park ([`parked::made_after`], which claude-acct unpark reads too). A park keeps its pane
/// (held dead, or a shell), so neither can be the parked pane: the server restarted, and pane ids
/// restart with it, so the same id may be a live claude's window, the row would read PARKED and the
/// pace line would send an unpark into it. Not the session's name: a renamed session keeps its pane.
/// A server that cannot be read, or a ledger with no pane, decides nothing (a running server lists a
/// pane, so an empty answer is no answer): the ledger stays. `panes` keeps each server's list for
/// the pass.
fn park_pane_gone(p: &Parked, panes: &mut HashMap<String, String>) -> bool {
    if p.pane.is_empty() {
        return false;
    }
    let list = panes.entry(p.server.clone()).or_insert_with(|| {
        let fmt = ["list-panes", "-a", "-F", "#{pane_id} #{session_created}"];
        tmux_read(&p.server, &fmt).unwrap_or_default()
    });
    pane_gone_in(list, &p.pane, p.parked)
}

/// [`park_pane_gone`] over one server's `<pane id> <session_created>` lines: an empty list decides
/// nothing, a pane missing from it is gone, and a listed pane is gone when its session came after the park.
fn pane_gone_in(list: &str, pane: &str, parked: u64) -> bool {
    if list.is_empty() {
        return false;
    }
    let mut rows = records(list).map(|l| l.split_whitespace());
    match rows.find_map(|mut f| (f.next() == Some(pane)).then(|| f.next())) {
        Some(Some(created)) => parked::made_after(created, parked),
        _ => true,
    }
}

/// One park ledger's row, or None when a live claude already holds its place.
fn parked_row(p: &Parked, live: &[String], panes: &[String]) -> Option<String> {
    let pane = format!("{}/{}", p.server, p.pane);
    let window = |t: &str| t.rfind(':').map_or(t.to_string(), |i| t[..i].to_string());
    let held = if p.session.contains(":%") {
        panes.contains(&pane)
    } else {
        let me = window(&p.target);
        live.iter().any(|t| window(t) == me)
    };
    if held {
        return None;
    }
    // A field the ledger lacks is null, as the jq this replaced wrote it.
    let s = |v: &str| {
        if v.is_empty() {
            Value::Null
        } else {
            Value::Str(v.to_string())
        }
    };
    let row = Value::obj(vec![
        ("target", Value::Str(p.target.clone())),
        ("pane", Value::Str(pane)),
        ("status", Value::Str("parked".into())),
        ("plan_mode", Value::Bool(false)),
        ("session_id", s(&p.session_id)),
        ("cwd", s(&p.cwd)),
        ("idle_since", Value::Num(p.parked as f64)),
        ("context_tokens", Value::Num(0.0)),
        ("plan_file", Value::Str(String::new())),
    ]);
    Some(row.to_json())
}

/// One agent-panel-shaped line, status parked, per park ledger in `dir` (agent-core `parked::load`)
/// whose tmux session (a `session:%pane` ledger: whose pane) has no live claude again, so a parked
/// session's git, PR and main facts are read like any other's. A ledger beside a live claude is
/// stale: the live row wins. A window ledger is one claude of a shared session (hub/dotfiles), whose
/// other windows stay live; it is stale only when a claude lives in its own pane, since the window
/// index its target recorded renumbers. `panel` is the live agent-panel rows (JSON lines).
pub fn parked_lines(panel: &str, dir: &Path) -> String {
    let rows = values(panel);
    let col = |k: &str| -> Vec<String> { rows.iter().map(|r| r.at(k).text()).collect() };
    let (live, panes) = (col("target"), col("pane"));
    let mut seen = HashMap::new();
    let mut out = String::new();
    for p in parked::load(dir) {
        if park_pane_gone(&p, &mut seen) {
            continue;
        }
        if let Some(row) = parked_row(&p, &live, &panes) {
            out.push_str(&row);
            out.push('\n');
        }
    }
    out
}

/// The local agent-panel lines, each one whose pane its tmux server no longer lists while that
/// server lists another pane in its window (`target`) re-marked `status: gone`, so it buckets PARKED:
/// its claude is gone and the window is another session's, so a nudge or an unpark sent there
/// would reach the wrong conversation (ar-12715, 2026-12-30: %1280 read STALLED while
/// dotfiles-agent-26:1 ran %4023). A gone pane whose window no live pane holds keeps its line
/// (STALLED as before), and a server that lists no pane decides nothing. One `list-panes` per
/// server; every other line is passed through as read.
pub fn vacated_lines(panel: &str) -> String {
    let mut lists: HashMap<String, String> = HashMap::new();
    vacated_in(panel, &mut |srv| {
        lists
            .entry(srv.to_string())
            .or_insert_with(|| {
                let fmt = [
                    "list-panes",
                    "-a",
                    "-F",
                    "#{pane_id} #{session_name}:#{window_index}",
                ];
                tmux_read(srv, &fmt).unwrap_or_default()
            })
            .clone()
    })
}

/// [`vacated_lines`] with each server's `<pane id> <session>:<window>` lines from `panes`.
fn vacated_in(panel: &str, panes: &mut dyn FnMut(&str) -> String) -> String {
    let mut out = String::new();
    for line in panel.lines() {
        let gone = fleet_base::json::parse(line).filter(|r| {
            let (pane, target) = (r.at("pane").text(), r.at("target").text());
            let (Some((srv, id)), Some((_, window))) =
                (pane.split_once('/'), target.split_once('/'))
            else {
                return false;
            };
            let list = panes(srv);
            let listed: Vec<(&str, &str)> =
                records(&list).filter_map(|l| l.split_once(' ')).collect();
            !listed.iter().any(|(p, _)| *p == id) && listed.iter().any(|(_, w)| *w == window)
        });
        match gone {
            Some(mut r) => {
                r.put("status", Value::Str("gone".into()));
                out.push_str(&r.to_json());
            }
            None => out.push_str(line),
        }
        out.push('\n');
    }
    out.truncate(out.trim_end_matches('\n').len());
    out
}

// --- stores -------------------------------------------------------------------------------

/// `:<root>:<root>:` of the stores (the agent store, the notes vault) that are repo roots, for
/// store_landed. store-sync commits and pushes both on its own and many writers share them, so
/// nothing in either is a session's to land by PR: as a repo it edited (#2719) or as its own cwd
/// (ar-3883). A store is only a repo root: one inside a bigger checkout must not make that whole
/// checkout unlandable. An unset store names none.
pub fn store_tops(stores: &[String]) -> String {
    let mut out = String::from(":");
    for s in stores.iter().filter(|s| !s.is_empty()) {
        let top = agent_core::forge::remote::git(s, &["rev-parse", "--show-toplevel"]);
        let real = fs::canonicalize(s).ok();
        if let Some(top) = top.filter(|t| real.is_some_and(|r| r.as_os_str() == t.as_str())) {
            out.push_str(&top);
            out.push(':');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json;
    use fleet_base::test_util::Scratch;

    const NOW: u64 = 1_800_000_000;

    fn ask(root: &Path, name: &str, body: &str) {
        let f = root.join("demo").join(format!("{name}.md"));
        fs::create_dir_all(f.parent().unwrap()).unwrap();
        fs::write(f, format!("id: {name}\n{body}")).unwrap();
    }

    #[test]
    fn a_pending_ask_is_its_owners_and_a_parked_one_says_until_when() {
        let s = Scratch::new("facts-asks");
        let root = s.0.join("asks");
        assert_eq!(
            pending_asks(&root, NOW).as_deref(),
            Some(""),
            "no store is no asks"
        );
        ask(
            &root,
            "a",
            "status: pending\ntask: ar-1\nclaude_session: sid-asker\nabout_pr: o/r#1\n",
        );
        ask(&root, "b", "status: pending\nclaude_session: \n");
        ask(&root, "c", "status: answered\nclaude_session: sid-asker\n");
        ask(
            &root,
            "e",
            "status: pending\nclaude_session: sid-asker\nparked_until: 2999-01-01T00:00:00Z\n",
        );
        ask(
            &root,
            "f",
            "status: pending\nclaude_session: sid-asker\nparked_until: 2000-01-01T00:00:00Z\n",
        );
        ask(
            &root,
            "g",
            "status: pending\nclaude_session: sid-one\nclaude_session: sid-two\n",
        );
        let p = pending_asks(&root, NOW).unwrap();
        assert_eq!(
            p,
            "sid-asker\ta\t\tar-1\to/r#1\nsid-asker\te\t2999-01-01T00:00:00Z\t\t\nsid-asker\tf\t\t\t\nsid-one\tg\t\t\t\nsid-two\tg\t\t\t\n"
        );
        assert_eq!(asks_for(&p, "sid-asker"), "a\ne\nf\n");
        assert_eq!(
            asks_for(&p, "sid-two"),
            "g\n",
            "every owner line, not only the first"
        );
        assert_eq!(asks_for(&p, "sid-neighbour"), "");
        assert_eq!(asks_for(&p, ""), "", "no session owns the unowned ask");
        assert_eq!(parked_of(&p, "a,e,f"), 1);
        assert_eq!(parked_of(&p, "a,f"), 0);
        assert_eq!(parked_of(&p, ""), 0);
        let file = s.0.join("not-a-dir");
        fs::write(&file, "").unwrap();
        assert_eq!(
            pending_asks(&file, NOW),
            None,
            "a store that cannot be read is a failed read"
        );
    }

    #[test]
    fn a_held_ask_hands_over_unless_this_session_joined_it_after_its_poster() {
        let p = "sid-poster\tJn1\t\nsid-9\tJn1\t\nsid-9\tOwn\t\n";
        // sid-9 joined Jn1 after its poster and does not run the holder: still its own wait
        assert_eq!(handed_asks(p, "Jn1\tsid-poster\nSb1\t", "sid-9"), "Sb1\n");
        // NEGATIVE CONTROL: the joiner that runs the holding item hands it over
        assert_eq!(
            handed_asks(p, "Jn1\tsid-x sid-9\nSb1\t", "sid-9"),
            "Jn1\nSb1\n"
        );
        assert_eq!(handed_asks(p, "Jn1\tsid-poster\nSb1\t", ""), "Jn1\nSb1\n");
        assert_eq!(
            handed_asks(p, "Jn1\tsid-poster\nSb1\t", "sid-poster"),
            "Jn1\nSb1\n"
        );
        assert_eq!(handed_asks(p, "", "sid-9"), "");
    }

    #[test]
    fn an_item_running_here_holds_its_tagged_asks_and_its_earlier_sessions_asks() {
        let p = "sid-old\tOld1\t\nsid-live\tLive1\t\nsid-new\tNew1\t\nsid-x\tTag1\t\n";
        let items = r#"{"slug":"a","tags":"x ask:Tag1=yes ask:Gone1","sessions":"sid-old sid-live sid-me sid-new"}
{"slug":"b","tags":"ask:Old1","sessions":"sid-new"}"#;
        assert_eq!(
            held_asks(p, items, "own:a,c moved on"),
            "Tag1\n",
            "a closed ask holds nothing"
        );
        assert_eq!(held_asks(p, items, "-"), "");
        let panel = r#"{"session_id":"sid-live"}"#;
        assert_eq!(
            item_asks(p, items, "own:a", "sid-me", panel),
            "Old1\n",
            "only sessions before this one, a live one owns its own"
        );
        assert_eq!(
            item_asks(p, items, "own:a", "sid-other", ""),
            "Live1\nNew1\nOld1\n",
            "not in the list: every session"
        );
        assert_eq!(
            item_asks(p, items, "moved:a moved on (done)", "sid-me", ""),
            ""
        );
        // filed for the item by a session that never ran it, live or not; one filed for another item is not
        let p = "sid-out\tFor1\t\ta\nsid-out\tFor2\t\tb\nsid-out\tNone1\t\t\n";
        let panel = r#"{"session_id":"sid-out"}"#;
        assert_eq!(item_asks(p, items, "own:a", "sid-me", panel), "For1\n");
        assert_eq!(item_asks(p, items, "-", "sid-me", panel), "");
        // about its PR (ar-13235), in any case; another PR, a validate item and the item's own run are not
        let of = |p: &str, tags: &str| {
            let it = format!(
                r#"{{"slug":"a","tags":"{tags}","open_pr":"O/r#8 o/r#9","sessions":"sid-me sid-run"}}"#
            );
            item_asks(p, &it, "own:a", "sid-me", "")
        };
        let p = "sid-out\tPr1\t\t\to/R#8\nsid-out\tPr2\t\t\to/r#80\nsid-run\tPr3\t\t\to/r#8\n";
        assert_eq!(of(p, ""), "Pr1\n");
        assert_eq!(of(p, "validate"), "");
        // filed outside the item: not its own, its earlier run's, a parked one, or one it also waits on
        let p = "sid-out\tOut\t\ta\nsid-me\tMine\t\t\nsid-run\tRun\t\ta\nsid-out\tPark\t2999-01-01T00:00:00Z\ta\nsid-out\tBoth\t\t\nsid-me\tBoth\t\t\n";
        let it = r#"{"slug":"a","sessions":"sid-run sid-me"}"#;
        let n = |rel: &str, ids: &[&str]| {
            let ids: Vec<String> = ids.iter().map(|s| s.to_string()).collect();
            outside_of(p, it, rel, "sid-me", &ids)
        };
        assert_eq!(n("own:a", &["Out", "Mine", "Run", "Park", "Both"]), 1);
        assert_eq!(n("own:a", &["Mine", "Run", "Park", "Both", "Gone"]), 0);
        assert_eq!(n("-", &["Mine"]), 0);
        // every ask an item's run posts names the item: a live or a later run's stays its own (ar-4650)
        let p = "sid-live\tLive1\t\ta\nsid-x\tLive1\t\ta\nsid-new\tNew1\t\ta\n";
        let panel = r#"{"session_id":"sid-live"}"#;
        assert_eq!(item_asks(p, items, "own:a", "sid-me", panel), "");
    }

    #[test]
    fn an_item_running_here_waits_on_the_ask_filed_for_it_and_on_no_other_items() {
        let p = "sid-me\tT1\t\tar-1\nsid-me\tX1\t\tar-9\nsid-old\tU1\t\t\nsid-me\tU1\t\t\nsid-x\tN1\t\t\n";
        let items = r#"{"slug":"ar-1","sessions":"sid-me"}
{"slug":"ar-2","sessions":"sid-me"}
{"slug":"ar-3","sessions":"sid-old sid-me"}
{"slug":"ar-4","ask":"N1","sessions":"sid-me"}"#;
        let ids = |s: &str| -> Vec<String> { s.split(',').map(String::from).collect() };
        let all = ids("T1,X1,U1,N1");
        let of = |rel: &str, ids: &[String]| asks_waited(p, items, rel, ids).join(" ");
        assert_eq!(of("own:ar-1", &all), "ar-1=T1", "filed for it");
        assert_eq!(
            of("own:ar-3", &all),
            "ar-3=U1",
            "no task, posted by its run"
        );
        assert_eq!(of("own:ar-4", &all), "ar-4=N1", "its ask: names it");
        assert_eq!(of("own:ar-1,ar-3", &all), "ar-1=T1 ar-3=U1");
        // negative controls: only an ask filed for another item, or joined after its poster; not
        // one of the session's own; an item that moved on
        assert_eq!(of("own:ar-2", &all), "");
        assert_eq!(of("own:ar-1", &ids("X1")), "");
        assert_eq!(of("moved:ar-1 moved on (done)", &all), "");
        assert_eq!(of("-", &all), "");
    }

    #[test]
    fn a_restored_panes_quiet_counts_from_its_last_entry_to_its_restore() {
        let r = "default/%3 1000000600\ndefault/%4 x\n";
        assert_eq!(quiet_before(r, "-", "default/%3", "1000000000"), "10");
        assert_eq!(
            quiet_before(r, "-", "default/%3", "1000000900"),
            "0",
            "never below 0"
        );
        assert_eq!(
            quiet_before(r, "razer", "default/%3", "1000000000"),
            "-",
            "a remote row"
        );
        assert_eq!(
            quiet_before(r, "-", "default/%4", "1000000000"),
            "-",
            "no epoch"
        );
        assert_eq!(
            quiet_before(r, "-", "default/%9", "1000000000"),
            "-",
            "not restored"
        );
        assert_eq!(quiet_before(r, "-", "default/%3", "-"), "-");
    }

    #[test]
    fn heavy_panes_reads_the_pane_column_of_the_assess_table() {
        let s = Scratch::new("facts-heavy");
        let fa = s.0.join("fleet-assess");
        fs::write(
            &fa,
            "#!/bin/sh\necho 'load 3'\necho 'PID CPU MEM AGE CMD WHO KIND PANE'\necho '1 9 9 1 cargo me build default/%2'\necho '2 9 9 1 node me test -'\necho '3 9 9 1 cargo me build default/%2'\necho\necho '4 9 9 1 x me y default/%9'\n",
        )
        .unwrap();
        fleet_base::status(Command::new("chmod").arg("+x").arg(&fa)).unwrap();
        assert_eq!(heavy_panes(fa.to_str().unwrap()), "default/%2\n");
        assert_eq!(
            heavy_panes("/nonexistent/fleet-assess"),
            "",
            "a failed read names none"
        );
    }

    #[test]
    fn a_park_ledger_reads_as_a_parked_row_until_a_live_claude_takes_its_place() {
        let s = Scratch::new("facts-parked");
        let dir = s.0.join("parked");
        fs::create_dir_all(&dir).unwrap();
        // a server no test runs: it answers nothing, so the ledger stays
        let srv = format!("fleet-test-none-{}", std::process::id());
        fs::write(dir.join("w1"), format!("server={srv}\nsession=agent-1\ntarget={srv}/agent-1:2\npane=%5\nsession_id=sid-p\ncwd=/w\nparked=1700000000\n")).unwrap();
        fs::write(dir.join(".tmp"), "server=x\n").unwrap();
        let row = parked_lines("", &dir);
        let v = json::parse(row.trim_end()).unwrap();
        assert_eq!(
            v.at("target").as_str(),
            Some(format!("{srv}/agent-1:2").as_str())
        );
        assert_eq!(v.at("pane").as_str(), Some(format!("{srv}/%5").as_str()));
        assert_eq!(v.at("status").as_str(), Some("parked"));
        assert_eq!(v.at("idle_since").f(), 1_700_000_000.0);
        assert_eq!(v.at("plan_file").as_str(), Some(""));
        // NEGATIVE CONTROL: a live claude in the same session (another window) makes it stale
        let live = format!(r#"{{"target":"{srv}/agent-1:0","pane":"{srv}/%1"}}"#);
        assert_eq!(parked_lines(&live, &dir), "");
        // a pane ledger is stale only while a claude lives in its own pane
        fs::remove_file(dir.join("w1")).unwrap();
        fs::write(
            dir.join("agent-1:%5"),
            format!("server={srv}\nsession=agent-1\npane=%5\n"),
        )
        .unwrap();
        assert_eq!(parked_lines(&live, &dir).lines().count(), 1);
        let own = format!(r#"{{"target":"{srv}/agent-1:0","pane":"{srv}/%5"}}"#);
        assert_eq!(parked_lines(&own, &dir), "");
        let v = json::parse(parked_lines(&live, &dir).trim_end()).unwrap();
        assert_eq!(
            v.at("session_id"),
            &Value::Null,
            "a ledger with no id says null, as jq did"
        );
        assert_eq!(v.at("idle_since").f(), 0.0);
    }

    #[test]
    fn a_gone_pane_whose_window_holds_another_pane_is_marked_gone_and_nothing_else_is() {
        // ar-12715, 2026-12-30: %1280 read STALLED while its window ran %4023.
        let row = r#"{"target":"lab/a:1","pane":"lab/%7","status":"idle","session_id":"sid-9"}"#;
        let other = r#"{"target":"lab/b:2","pane":"lab/%3","status":"busy","session_id":"sid-3"}"#;
        let panel = format!("{row}\n{other}");
        let run = |list: &str| vacated_in(&panel, &mut |_| list.to_string());
        let out = run("%8 a:1\n%3 b:2\n");
        let v = json::parse(out.lines().next().unwrap()).unwrap();
        assert_eq!(v.at("status").as_str(), Some("gone"));
        assert_eq!(
            out.lines().nth(1),
            Some(other),
            "a live row passes through as read"
        );
        // NEGATIVE CONTROLS: its pane still listed, a gone pane on a window no live pane holds
        // (both died with it), and a server that lists nothing all decide nothing
        assert_eq!(run("%7 a:1\n%8 a:1\n%3 b:2\n"), panel);
        assert_eq!(run("%3 b:2\n"), panel);
        assert_eq!(run(""), panel);
    }

    #[test]
    fn a_park_with_its_pane_gone_or_recycled_is_no_row_but_an_unreadable_server_keeps_it() {
        // ar-2679, 2026-11-17: ledgers outlived a lab restart, so the pace line unparked into a live window.
        let at = 1_700_000_000;
        // the server answers nothing: nothing says the pane is gone, so the park stays
        assert!(!pane_gone_in("", "%9", at));
        // its pane is still there, in a session made before the park
        assert!(!pane_gone_in(
            &format!("%1 {}\n%9 {}\n", at + 10, at - 7200),
            "%9",
            at
        ));
        // the server restarted: the pane id is gone ...
        assert!(pane_gone_in(&format!("%1 {at}\n%2 {at}\n"), "%9", at));
        // ... or recycled by a session made after the park
        assert!(pane_gone_in(&format!("%9 {}\n", at + 60), "%9", at));
        // a park with no time decides nothing about a listed pane
        assert!(!pane_gone_in(&format!("%9 {}\n", at + 60), "%9", 0));
    }

    #[test]
    fn a_store_is_a_top_only_at_its_repo_root() {
        let s = Scratch::new("facts-tops");
        let (repo, inner) = (s.0.join("store"), s.0.join("store/sub"));
        fs::create_dir_all(&inner).unwrap();
        agent_core::git_fixture::git(&repo, &["init", "-q"]);
        let r = repo.to_str().unwrap().to_string();
        assert_eq!(store_tops(&[r.clone(), String::new()]), format!(":{r}:"));
        assert_eq!(
            store_tops(&[inner.to_str().unwrap().into()]),
            ":",
            "inside a checkout is no store"
        );
        assert_eq!(store_tops(&["/nonexistent/store".into()]), ":");
    }
}
