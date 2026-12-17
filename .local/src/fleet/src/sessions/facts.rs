//! fleet-sessions' fact reads that call nothing back into the pass: the pending asks and which of
//! them a session owns, holds or was handed (`pending_asks`, `asks_for`, `item_asks`, `held_asks`,
//! `handed_asks`, `parked_of`), the pane reads (`heavy_panes`, `restored_panes`, `quiet_before`,
//! `parked_lines` with `park_pane_gone`) and the stores' roots (`store_tops`). lib/facts.sh keeps
//! one-line wrappers under the old names, which collect calls per pass or per row. The reads that
//! run MAIN_LIVE and MAIN_STREAKS (`main_state`, `pr_stuck`) stay in bash with the other readers of
//! those programs (`.local/lib/main-state.sh`), so the rule keeps one home.

use crate::json::{self, Value};
use agent_core::asks::{files, Ask, Scope};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::process::{Command, Stdio};

/// The lines of `text` as awk reads them: a last line with no newline counts, an empty text has none.
fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.strip_suffix('\n')
        .unwrap_or(text)
        .split('\n')
        .filter(move |_| !text.is_empty())
}

/// Each value of a JSON-lines text, as jq's `inputs` reads them: the first text that does not
/// parse ends the stream, as jq stops there.
fn values(text: &str) -> Vec<Value> {
    json::stream(text)
        .map_while(Result::ok)
        .map(|(v, _)| v)
        .collect()
}

fn joined(set: BTreeSet<String>) -> String {
    set.into_iter().map(|s| s + "\n").collect()
}

/// The stdout of a command, stderr dropped, whatever its exit: the bash piped it on regardless.
fn stdout_of(cmd: &mut Command) -> String {
    cmd.stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

// --- asks ---------------------------------------------------------------------------------

/// The pending asks under `root`, one `<claude session>\t<ask id>\t<parked_until>` line per owner
/// line (a blocker ask names every session it stops), in the order the shell glob `*/*.md` lists
/// them. A parked ask still holds its session: it waits on the human's later step, so the session
/// is NEEDS with a reason that says parked, which the shepherd neither escalates nor nudges (ar-7872:
/// with parked asks dropped, the 11-29 parks moved three sessions with work left to STALLED and into
/// the fleet-bottleneck KPI). The third column is `parked_until` while the ask is parked, else empty.
/// None when the store is there but cannot be read: collect marks its pass blind (tick keeps every
/// last cell, as for a failed panel read) rather than drop every NEEDS. No store is no asks.
pub fn pending_asks(root: &Path, now: u64) -> Option<String> {
    match fs::read_dir(root) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Some(String::new()),
        Err(_) => return None,
        Ok(_) => {}
    }
    let hidden = |p: &Path| {
        p.file_name()
            .is_some_and(|n| n.as_encoded_bytes().starts_with(b"."))
    };
    let mut paths: Vec<_> = files(root, Scope::All)
        .into_iter()
        .filter(|p| !hidden(p) && !p.parent().is_some_and(hidden))
        .collect();
    paths.sort();
    let mut out = String::new();
    for p in paths {
        let Some(ask) = Ask::read(&p) else { continue };
        if ask.get("status") != "pending" {
            continue;
        }
        let id = p
            .file_stem()
            .map(|s| s.to_string_lossy())
            .unwrap_or_default();
        let until = if ask.parked(now) {
            ask.get("parked_until")
        } else {
            ""
        };
        for sid in ask
            .all("claude_session")
            .into_iter()
            .filter(|s| !s.is_empty())
        {
            out.push_str(&format!("{sid}\t{id}\t{until}\n"));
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
    lines(pending)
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
    lines(pending)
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
    for l in lines(pending) {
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
    for l in lines(qheld) {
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
/// (`own:a,b moved on ...` gives `,a,b,`), else None.
fn own_list(rel: &str, kinds: &[&str]) -> Option<String> {
    let (kind, rest) = rel.split_once(':')?;
    kinds.contains(&kind).then(|| {
        let slugs = rest.split(' ').next().unwrap_or("");
        format!(",{slugs},")
    })
}

/// The live items (JSON lines) whose slug is in `own` (`,a,b,`).
fn owned<'a>(items: &'a [Value], own: &'a str) -> impl Iterator<Item = &'a Value> {
    items.iter().filter(move |i| {
        i.at("slug")
            .as_str()
            .is_some_and(|s| own.contains(&format!(",{s},")))
    })
}

/// The pending asks an item running here (`own:`, never a waiting `here:`) holds through an
/// `ask:<id>[=<option>]` tag, one id per line. They are this session's to wait on, whoever posted
/// them: the qheld hand-over (ar-764) takes such an ask from its poster, and gave it to nobody, so
/// the holder read STALLED (ar-5878: agent-39, OtPvmy, 9h).
pub fn held_asks(pending: &str, items: &str, rel: &str) -> String {
    let Some(own) = own_list(rel, &["own"]) else {
        return String::new();
    };
    let open: HashSet<&str> = lines(pending)
        .filter_map(|l| l.split('\t').nth(1).filter(|id| !id.is_empty()))
        .collect();
    let items = values(items);
    let mut out = BTreeSet::new();
    for item in owned(&items, &own) {
        let tags = item.at("tags").as_str().unwrap_or("");
        for tag in tags.split_whitespace() {
            let Some(id) = tag.strip_prefix("ask:") else {
                continue;
            };
            let id = id.split('=').next().unwrap_or("");
            if open.contains(id) {
                out.insert(id.to_string());
            }
        }
    }
    joined(out)
}

/// The pending asks the item's earlier sessions filed (its `sessions:`, in order, before `me`), one
/// id per line, skipping a session a panel row shows live: it owns its ask (ar-4650). `rel` is
/// item_of's answer (`own:` or `here:`), `panel` the agent-panel rows (JSON lines).
pub fn item_asks(pending: &str, items: &str, rel: &str, me: &str, panel: &str) -> String {
    let Some(own) = own_list(rel, &["own", "here"]) else {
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
    for item in owned(&items, &own) {
        let list: Vec<&str> = item
            .at("sessions")
            .as_str()
            .unwrap_or("")
            .split(' ')
            .filter(|s| !s.is_empty())
            .collect();
        let before = list.iter().position(|s| *s == me).unwrap_or(list.len());
        sib.extend(
            list[..before]
                .iter()
                .filter(|s| !live.contains(**s))
                .map(|s| s.to_string()),
        );
    }
    sib.iter().map(|s| asks_for(pending, s)).collect()
}

// --- panes --------------------------------------------------------------------------------

/// The panes (`<server>/<pane id>`, agent-panel's `.pane`) holding a heavy process, one per line,
/// from the PANE column (the 8th) of `assess`'s table, the one after its `PID ` header up to the
/// first blank line. Keyed on the pane, not the tmux session: one session's windows are separate
/// agents, and a build in one is not work in the others (ar-290).
pub fn heavy_panes(assess: &str) -> String {
    let table = stdout_of(&mut Command::new(assess));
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
        for l in lines(&stdout_of(
            Command::new("tmux").args(["-L", &srv]).args(fmt),
        )) {
            out.push_str(&format!("{srv}/{l}\n"));
        }
    }
    out
}

/// quiet_before_min: the minutes a restored pane's conversation had been quiet when its server was
/// last seen alive (its last entry, `since`, to its `@fleet_restored` epoch), or `-` for a remote
/// row (`host` other than `-`) or a pane restore did not reopen. CLOSE_JQ adds it to the age: the
/// pane's claude is new, its conversation is not (ar-4141).
pub fn quiet_before(restored: &str, host: &str, pane: &str, since: &str) -> String {
    let since: f64 = since.parse().unwrap_or(0.0);
    if host != "-" || since.is_nan() || since <= 0.0 {
        return "-".into();
    }
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    lines(restored)
        .map(|l| l.split_whitespace())
        .filter_map(|mut f| Some((f.next()?, f.next()?)))
        .find(|(p, at)| *p == pane && digits(at))
        .and_then(|(_, at)| at.parse::<f64>().ok())
        .map_or("-".into(), |at| {
            (((at - since) / 60.0).trunc().max(0.0) as i64).to_string()
        })
}

/// A park ledger's `key=value` lines, a later line of a key winning.
fn ledger_fields(text: &str) -> HashMap<String, String> {
    lines(text)
        .filter_map(|l| l.split_once('='))
        .filter(|(k, _)| !k.is_empty() && k.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// Whether a park ledger's tmux server answers and its pane is gone, or sits in a session created
/// after the park. A park keeps its pane (held dead, or a shell), so neither can be the parked
/// pane: the server restarted, and pane ids restart with it, so the same id may be a live claude's
/// window, the row would read PARKED and the pace line would send an unpark into it. Not the
/// session's name: a renamed session keeps its pane. A server that cannot be read, or a ledger with
/// no pane, decides nothing (a running server lists a pane, so an empty answer is no answer): the
/// ledger stays. `panes` keeps each server's list for the pass.
fn park_pane_gone(p: &HashMap<String, String>, panes: &mut HashMap<String, String>) -> bool {
    let get = |k: &str| p.get(k).map_or("", String::as_str);
    let (srv, pane, parked) = (get("server"), get("pane"), get("parked"));
    if srv.is_empty() || pane.is_empty() {
        return false;
    }
    let list = panes.entry(srv.to_string()).or_insert_with(|| {
        let fmt = ["list-panes", "-a", "-F", "#{pane_id} #{session_created}"];
        Command::new("tmux")
            .args(["-L", srv])
            .args(fmt)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default()
    });
    if list.is_empty() {
        return false;
    }
    let mut rows = lines(list).map(|l| l.split_whitespace());
    let created = rows.find_map(|mut f| (f.next() == Some(pane)).then(|| f.next().unwrap_or("")));
    let Some(created) = created.filter(|c| !c.is_empty()) else {
        return true;
    };
    let whole = |s: &str| {
        s.parse::<u64>()
            .ok()
            .filter(|_| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
    };
    matches!((whole(created), whole(parked)), (Some(c), Some(p)) if c > p)
}

/// One park ledger's row, or None when a live claude already holds its place.
fn parked_row(
    name: &str,
    p: &HashMap<String, String>,
    live: &[String],
    panes: &[String],
) -> Option<String> {
    let s = |k: &str| p.get(k).map_or(Value::Null, |v| Value::Str(v.clone()));
    let at = |k: &str| s(k).text();
    let target = p
        .get("target")
        .cloned()
        .unwrap_or_else(|| format!("{}/{}", at("server"), at("session")));
    let pane = format!("{}/{}", at("server"), at("pane"));
    let window = |t: &str| t.rfind(':').map_or(t.to_string(), |i| t[..i].to_string());
    let held = if name.contains(":%") {
        panes.contains(&pane)
    } else {
        let me = window(&target);
        live.iter().any(|t| window(t) == me)
    };
    if held {
        return None;
    }
    let idle = p
        .get("parked")
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|n| n.is_finite());
    let row = Value::obj(vec![
        ("target", Value::Str(target)),
        ("pane", Value::Str(pane)),
        ("status", Value::Str("parked".into())),
        ("plan_mode", Value::Bool(false)),
        ("session_id", s("session_id")),
        ("cwd", s("cwd")),
        ("idle_since", Value::Num(idle.unwrap_or(0.0))),
        ("context_tokens", Value::Num(0.0)),
        ("plan_file", Value::Str(String::new())),
    ]);
    Some(row.to_json())
}

/// One agent-panel-shaped line, status parked, per park ledger in `dir` whose tmux session (a
/// `session:%pane` ledger: whose pane) has no live claude again, so a parked session's git, PR and
/// main facts are read like any other's. A ledger beside a live claude is stale: the live row wins.
/// A window ledger is one claude of a shared session (hub/dotfiles), whose other windows stay
/// live; it is stale only when a claude lives in its own pane, since the window index its target
/// recorded renumbers. `panel` is the live agent-panel rows (JSON lines).
pub fn parked_lines(panel: &str, dir: &Path) -> String {
    let rows = values(panel);
    let col = |k: &str| -> Vec<String> { rows.iter().map(|r| r.at(k).text()).collect() };
    let (live, panes) = (col("target"), col("pane"));
    let mut names: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.'))
        .collect();
    names.sort();
    let mut seen = HashMap::new();
    let mut out = String::new();
    for name in names {
        let path = dir.join(&name);
        let Some(text) = path.is_file().then(|| fs::read(&path).ok()).flatten() else {
            continue;
        };
        let p = ledger_fields(&String::from_utf8_lossy(&text));
        if park_pane_gone(&p, &mut seen) {
            continue;
        }
        if let Some(row) = parked_row(&name, &p, &live, &panes) {
            out.push_str(&row);
            out.push('\n');
        }
    }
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
        let top = stdout_of(Command::new("git").args(["-C", s, "rev-parse", "--show-toplevel"]));
        let top = top.trim_end_matches('\n');
        let real = fs::canonicalize(s).ok();
        if !top.is_empty() && real.is_some_and(|r| r.as_os_str() == top) {
            out.push_str(top);
            out.push(':');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::Scratch;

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
        ask(&root, "a", "status: pending\nclaude_session: sid-asker\n");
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
            "sid-asker\ta\t\nsid-asker\te\t2999-01-01T00:00:00Z\nsid-asker\tf\t\nsid-one\tg\t\nsid-two\tg\t\n"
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
        assert_eq!(
            held_asks(p, items, "here:a"),
            "",
            "a waiting item holds no ask"
        );
        assert_eq!(held_asks(p, items, "-"), "");
        let panel = r#"{"session_id":"sid-live"}"#;
        assert_eq!(
            item_asks(p, items, "own:a", "sid-me", panel),
            "Old1\n",
            "only sessions before this one, a live one owns its own"
        );
        assert_eq!(
            item_asks(p, items, "here:a", "sid-other", ""),
            "Live1\nNew1\nOld1\n",
            "not in the list: every session"
        );
        assert_eq!(
            item_asks(p, items, "moved:a moved on (done)", "sid-me", ""),
            ""
        );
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
        Command::new("chmod").arg("+x").arg(&fa).status().unwrap();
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
    fn a_store_is_a_top_only_at_its_repo_root() {
        let s = Scratch::new("facts-tops");
        let (repo, inner) = (s.0.join("store"), s.0.join("store/sub"));
        fs::create_dir_all(&inner).unwrap();
        Command::new("git")
            .args(["init", "-q"])
            .arg(&repo)
            .status()
            .unwrap();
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
