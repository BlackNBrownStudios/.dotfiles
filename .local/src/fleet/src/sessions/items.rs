//! fleet-sessions' reads of a row's queue item: which item the session runs or left (`item_of`),
//! the `after:` item that holds it (`chain_hold`), its [dispatch:] tag (`dispatch_tag`), the doc+ask
//! hand-over it filed (`handoff_of`) and the plan its phases are read from (`row_plan`: the item's
//! own plan, then that plan's one home) with its phases (`plan_facts`, over `fleet_store::plans`).

use super::facts::values;
use super::{git, health};
use fleet_base::ere::digits;
use fleet_base::json::{self, Value};
use fleet_store::plans;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::time::UNIX_EPOCH;

/// Who a row is, for `item_of`: its Claude session id, its `[<host>@]<server>:<tmux session>`,
/// whether it is the one claude in that tmux session, and when it started.
struct Row<'a> {
    sid: &'a str,
    me: &'a str,
    /// `me` without its `<host>@`: what an item records as its session:.
    bare: &'a str,
    /// The machine the row is on: the `<host>@` of a worker's row, else this one (FLEET_HOST).
    rhost: &'a str,
    solo: bool,
    start: Option<f64>,
}

/// What `item_of` has read so far, in queue order.
#[derive(Default)]
struct Join {
    own: String,
    rev: Option<String>,
    moved: Option<String>,
    gaveup: bool,
}

/// A number as awk reads one, 0 when it is none.
fn awk_num(s: &str) -> f64 {
    s.trim().parse().unwrap_or(0.0)
}

impl Join {
    /// Read one qitems line: `<state>\t<session>\t<sessions>\t<slug>\t<finished epoch>\t<pr>\t<outcome>\t<host>`.
    fn read(&mut self, r: &Row, line: &str) {
        let f: Vec<&str> = line.split('\t').collect();
        let g = |i: usize| f.get(i).copied().unwrap_or("");
        let (state, sess, sessions, slug, pr, host) = (g(0), g(1), g(2), g(3), g(5), g(7));
        let bysid = !r.sid.is_empty() && sessions.split_whitespace().any(|s| s == r.sid);
        let bysess = r.solo && sess == r.me && sessions == "-";
        if !bysid && !bysess {
            return;
        }
        let newest = !r.sid.is_empty() && sessions.split_whitespace().last() == Some(r.sid);
        let onhost = matches!(host, "" | "-") || r.rhost.is_empty() || host == r.rhost || newest;
        if !bysid && !onhost {
            return;
        }
        let mine = sess == r.me || (bysid && (sess == "-" || sess == r.bare));
        if matches!(state, "running" | "review") && onhost && mine {
            if state == "running" {
                if !self.own.is_empty() {
                    self.own.push(',');
                }
                self.own.push_str(slug);
            } else if self.rev.is_none() {
                self.rev = Some(format!(
                    "{slug} pr {}",
                    if pr.is_empty() { "-" } else { pr }
                ));
            }
            return;
        }
        if state == "done" && !bysid && !r.start.is_some_and(|s| awk_num(g(4)) >= s) {
            return;
        }
        // A done item that gave its work up (cancelled or failed) says so, with the PR it recorded:
        // its open PR then stays with the item (pr_left). Any other match outranks it, so a retry
        // queued or running elsewhere is never hidden.
        if self.moved.is_some() && !self.gaveup {
            return;
        }
        let outcome = g(6);
        self.gaveup = state == "done" && matches!(outcome, "cancelled" | "failed");
        let at = if self.gaveup && !matches!(pr, "" | "-") {
            format!("{outcome} pr {pr}")
        } else if self.gaveup || matches!(state, "done" | "queued") {
            (if self.gaveup { outcome } else { state }).to_string()
        } else {
            format!("{state} in {sess}")
        };
        self.moved = Some(format!("{slug} moved on ({at})"));
    }
}

/// The queue item this session worked, from qitems (one line per item, `Join::read`'s fields):
/// `own:<slug>[,<slug>...]` while any runs here (every one, so a merged side item never hides the
/// one still open), else `review:<slug> pr <n|->` for one this session parked in review, else
/// `moved:<slug> moved on (<where>)` once it is done, requeued or running elsewhere, else `-`. A done item cancelled or failed reads `(cancelled[ pr <n>])` or
/// `(failed[ pr <n>])`, and any other match outranks it.
///
/// sessions: (Claude session ids) is the match for an item that records them; an item that
/// recorded no session: (added by hand) is here when it names this Claude session. session: (the
/// tmux session) counts only for one that records no sessions:, when `solo` (one claude lives
/// there), and a done item by it only when it finished after `start`: worktree names are recycled
/// (fleet-dispatch claude_gone reads the same rule). A worker's row is `<host>@<server>:<session>`
/// while its item records the bare `<server>:<session>`: with its sessions: id it is here too
/// (ar-5878). An item whose host: names another machine than the row's (`local_host` for a row
/// with no `<host>@`) is that machine's unless this session is the newest in its sessions:; joined
/// by the tmux name alone it is no match (worktree and tmux names repeat on every machine), and
/// joined by an older session id it moved on, never here (ar-8936).
///
/// A worker's row read `moved:` for every razer row before the bare match, so its item's asks and
/// plan went unread (ar-5878). A `review:` item's open PR is the item's, and fleet-dispatch's reap
/// owns it once the session ends (own_parked_pr gives a red one a fix-ci session and a green one a
/// lander), so the session is finished: 2026-11-11 such sessions read "PR open" as unfinished,
/// wind-down refused, and the reap, which waits for the session to end, never took over. A `-` or
/// `moved:` answer whose open PR another open item names in its pr: is handed to that item instead
/// (collect's handed:, ar-5184), and any answer but `review:` whose open PR a live land step names,
/// to that step (handed_item, ar-9523).
pub fn item_of(
    qitems: &str,
    sid: &str,
    me: &str,
    solo: &str,
    start: &str,
    local_host: &str,
) -> String {
    let bare = match me.find(['@', ':']) {
        Some(i) if me.as_bytes()[i] == b'@' => &me[i + 1..],
        _ => me,
    };
    let rhost = if bare.len() != me.len() {
        &me[..me.len() - bare.len() - 1]
    } else {
        local_host
    };
    let row = Row {
        sid,
        me,
        bare,
        rhost,
        solo: solo.trim().parse::<f64>().is_ok_and(|n| n == 1.0),
        start: digits(start).then(|| awk_num(start)),
    };
    let mut j = Join::default();
    for l in fleet_base::text::records(qitems) {
        j.read(&row, l);
    }
    match (j.own.is_empty(), j.rev, j.moved) {
        (false, _, _) => format!("own:{}", j.own),
        (_, Some(r), _) => format!("review:{r}"),
        (_, _, Some(m)) => format!("moved:{m}"),
        _ => "-".to_string(),
    }
}

fn slug_of(v: &Value) -> &str {
    v.at("slug").as_str().unwrap_or("")
}

fn open(v: &Value) -> bool {
    v.at("state").as_str() != Some("done")
}

/// The slug of another session's item that one of the session's live items (`own`, a comma list,
/// for relation `own` or `review`) is `after:` and that is not done, else None. A live `after:`
/// holds the item until it closes ok (agent-queue, src/queue/hold.rs), so such a session waits on
/// it and is not stalled (ar-4314, ar-4420: sessions read STALLED on a held chain, 2026-11-21). A
/// queued dependency holds it too. A
/// dependency that is done, ok or not, is no wait: ok releases it, and any other close never does, which is the session's to
/// resolve. One of the session's own slugs is no wait either. `q` is the row's queue lines (q_row).
pub fn chain_hold(q: &str, own: &str, rel: &str) -> Option<String> {
    if !matches!(rel, "own" | "review") || matches!(own, "" | "-") {
        return None;
    }
    let own = format!(",{own},");
    let names = |s: &str| own.contains(&format!(",{s},"));
    let all = values(q);
    let deps: Vec<&str> = all
        .iter()
        .filter(|v| open(v) && names(slug_of(v)))
        .flat_map(|v| v.at("after").as_str().unwrap_or("").split(' '))
        .filter(|d| !d.is_empty() && !names(d))
        .collect();
    all.iter()
        .filter(|v| open(v))
        .filter_map(|v| v.at("slug").as_str())
        .find(|s| deps.contains(s))
        .map(str::to_string)
}

/// The row's [dispatch: <project>: <slug>] tag from collect's items (`<slug>\t<project>: <slug>`
/// lines), else `-`. It is the row's own item by item_of's join (relation `own` or `review`, its
/// comma list `slugs`), never its tmux lane: a recycled lane would show the previous Claude's item
/// (ar-860).
pub fn dispatch_tag(items: &str, rel: &str, slugs: &str) -> String {
    let list = format!(",{slugs},");
    let tag = matches!(rel, "own" | "review")
        .then(|| {
            fleet_base::text::records(items).find_map(|l| {
                let (slug, rest) = l.split_once('\t').unwrap_or((l, ""));
                let tag = rest.split('\t').next().unwrap_or("");
                list.contains(&format!(",{slug},")).then_some(tag)
            })
        })
        .flatten()
        .unwrap_or("");
    if tag.is_empty() { "-" } else { tag }.to_string()
}

/// `<ask id>\t<doc>` when item_of's answer (`own:` or `moved:`, its first slug) is an item of a
/// doc+ask kind (kinds.json `exit`, by the item's `type`) that has handed its work over: its
/// `report` doc exists (`~` is `home`) and its `ask` is filed under `asks`. That ask is the
/// deliverable, so it is not the session's open question, and the item has moved on. `items` is
/// collect's qhand, the JSON lines of the doc+ask items with a report and an ask.
pub fn handoff_of(items: &str, answer: &str, asks: &Path, home: &str) -> Option<String> {
    let (kind, rest) = answer.split_once(':')?;
    if !matches!(kind, "own" | "moved") {
        return None;
    }
    let slug = rest.split(' ').next().unwrap_or("");
    let all = values(items);
    let item = all.iter().find(|v| v.at("slug").as_str() == Some(slug))?;
    let (ask, doc) = (item.at("ask").as_str()?, item.at("report").as_str()?);
    let path = match doc.strip_prefix('~') {
        Some(rest) => format!("{home}{rest}"),
        None => doc.to_string(),
    };
    let filed = fs::read_dir(asks).ok()?.flatten().any(|e| {
        !e.file_name().to_string_lossy().starts_with('.')
            && fs::symlink_metadata(e.path().join(format!("{ask}.md"))).is_ok()
    });
    (!ask.is_empty() && Path::new(&path).is_file() && filed).then(|| format!("{ask}\t{doc}"))
}

/// A file's mtime in epoch seconds, through a last link when `follow`, as `stat [-L] -c %Y`.
fn mtime(p: &Path, follow: bool) -> Option<i64> {
    let m = if follow {
        fs::metadata(p)
    } else {
        fs::symlink_metadata(p)
    };
    let t = m.ok()?.modified().ok()?;
    Some(t.duration_since(UNIX_EPOCH).ok()?.as_secs() as i64)
}

/// The plan this session wrote for its item (one-shot step 1: `<home>/.claude/plans/<slug>.md`),
/// the first of `slugs`' (a comma list, or -) that exists and is not older than `started`, else
/// `fallback` (- for none). A file older than this claude is an earlier run's of a reused slug. It
/// outranks the plan the transcript last landed against or ticked (collect), so a session that
/// ticked a phase in another plan reads its own (ar-379).
fn item_plan(slugs: &str, started: &str, fallback: &str, home: &str) -> String {
    if let Some(t) = digits(started)
        .then(|| started.parse::<i64>().ok())
        .flatten()
    {
        let list = slugs.strip_prefix('-').unwrap_or(slugs);
        for sl in list.split([',', '\n']).filter(|s| !s.is_empty()) {
            let f = format!("{home}/.claude/plans/{sl}.md");
            if Path::new(&f).is_file() && mtime(Path::new(&f), false).is_some_and(|m| m >= t) {
                return f;
            }
        }
    }
    if fallback.is_empty() { "-" } else { fallback }.to_string()
}

/// The one live project dir of the plan store (not `_archive`, `_unscoped`) that holds a file named
/// `b`, links followed; None for none or more than one.
fn project_copy(store: &str, b: &str) -> Option<String> {
    let mut hits = fs::read_dir(store)
        .ok()?
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('_'))
        .map(|e| format!("{store}/{}/{b}", e.file_name().to_string_lossy()))
        .filter(|p| Path::new(p).is_file());
    let one = hits.next()?;
    hits.next().is_none().then_some(one)
}

/// The plan phases are read from for plan file `f`: the one home of the plan, `store`
/// (~/.agent/plans), never a plan-mode copy. A file under `<home>/.claude*/plans` that is a real
/// file (an account whose plans dir claude-acct has not linked to _live, a peer store-sync has not
/// reached) is a copy that goes stale: 2026-11-18 the tilecast coordinator read 0/5 overdue from
/// one while 2/5 had landed in the canonical plan (ar-3465). A link into the store already is the
/// canonical file. The copy's canonical is `_live/<same name>`, else the one live project dir that
/// holds a file of that name, else the archived plan of that name; with none, or when the candidate is older than the copy (an
/// earlier run's plan of a reused slug, as item_plan rejects), the copy is all there is.
fn canonical_plan(f: String, home: &str, store: &str) -> String {
    let copy = f
        .strip_prefix(&format!("{home}/.claude"))
        .and_then(|r| r.strip_suffix(".md"))
        .is_some_and(|m| m.contains("/plans/"));
    let p = Path::new(&f);
    if !copy || !p.is_file() {
        return f;
    }
    let real = fs::canonicalize(p).map_or(f.clone(), |r| r.to_string_lossy().into_owned());
    if real.starts_with(&format!("{store}/")) {
        return f;
    }
    let b = f.rsplit('/').next().unwrap_or("");
    let live = format!("{store}/_live/{b}");
    let there = |p: &String| Path::new(p).is_file();
    let c = Some(live.clone())
        .filter(there)
        .or_else(|| project_copy(store, b))
        .or_else(|| Some(agent_core::paths::plan_file(&live)).filter(there));
    match (c, mtime(p, false)) {
        (Some(c), Some(fm)) if mtime(Path::new(&c), true).is_some_and(|cm| cm >= fm) => c,
        _ => f,
    }
}

/// A row's plan: `item_plan`'s answer, then its one home (`canonical_plan`).
pub fn row_plan(slugs: &str, started: &str, fallback: &str, home: &str, store: &str) -> String {
    canonical_plan(item_plan(slugs, started, fallback, home), home, store)
}

/// A plan's phase key as one cell: each name ended by `\x1f`, empty for a keyless plan.
fn key_cell(file: &str) -> String {
    plans::phase_key(file)
        .iter()
        .map(|k| format!("{k}\x1f"))
        .collect()
}

/// `<phase key> TAB <plan file>` for each plan a queue item of this pass names (`qall`), read once a
/// pass into `plan_keys`. A keyless plan still names its file, for `copy_of`'s own-name check.
fn plan_keys(cache: &Path) -> String {
    git::pass_fill(&cache.join("plan_keys"), || {
        let q = fs::read_to_string(cache.join("qall")).unwrap_or_default();
        let files: BTreeSet<String> = json::stream(&q)
            .map_while(Result::ok)
            .map(|(v, _)| v.at("plan").clone())
            .filter(Value::truthy)
            .map(|p| p.text())
            .collect();
        files
            .iter()
            .map(|f| format!("{}\t{f}\n", key_cell(f)))
            .collect()
    })
}

/// The one plan a queue item of this pass names that `plan` is a copy of under another file name,
/// its phase names the same (`phase_key`), or nothing. Plan mode names a plan at random, and a
/// planner chat that queues its phases often writes them to a named plan first, so the items name
/// that one: 2026-11-14 hub/dotfiles:9, :10 and :13 read LANDED with a next phase while every phase
/// was a queue item of the named plan. A plan an item names itself (by file name), or one whose
/// phases match two named plans, is its own.
fn copy_of(plan: &str, cache: &Path) -> Option<String> {
    let keys = plan_keys(cache);
    let rows: Vec<(&str, &str)> = keys
        .split('\n')
        .filter(|l| !l.is_empty())
        .map(|l| l.split_once('\t').unwrap_or((l, "")))
        .map(|(k, rest)| (k, rest.split('\t').next().unwrap_or("")))
        .collect();
    let base = |f: &str| f.rsplit('/').next().unwrap_or("").to_string();
    if rows.iter().any(|(_, f)| base(f) == base(plan)) {
        return None;
    }
    let own = key_cell(plan);
    let mut same = rows.iter().filter(|(k, _)| !own.is_empty() && *k == own);
    match (same.next(), same.next()) {
        (Some((_, f)), None) => Some(f.to_string()),
        _ => None,
    }
}

/// The copy's states over the plan's open phases, when both list as many phases.
fn merged(list: &[Value], copy: &[Value]) -> Option<Vec<Value>> {
    (list.len() == copy.len()).then(|| {
        list.iter()
            .zip(copy)
            .map(|(p, c)| {
                let mut p = p.clone();
                if p.at("state").as_str() == Some("open") {
                    p.put("state", c.at("state").clone());
                }
                p
            })
            .collect()
    })
}

/// A row's plan facts, `\x1f` between them: its plan (`row_plan` for a row on this machine, HOST
/// `-`, else PLAN), done, total, next phase, the PHASES cell, the plan its list is read from and
/// that list (plan_phase_list's JSON). A copy of a queued plan under another file name with a
/// phase open reads as that plan (`copy_of`): the items name it and record its phases.
pub fn plan_facts(w: [&str; 5], home: &str, store: &str, cache: &Path) -> String {
    let [host, slugs, started, planf, inplan] = w;
    let fallback = if planf.is_empty() { "-" } else { planf };
    let plan = match host {
        "-" => row_plan(slugs, started, fallback, home, store),
        _ => planf.to_string(),
    };
    let plan = agent_core::paths::plan_file(&plan);
    let [mut done, mut total, mut next] = plans::counts(&plan);
    let mut phases = health::phases_word(&plan, inplan, &done, &total);
    let mut list = plans::phase_list(&plan);
    let mut plist = plan.clone();
    let open = done.parse::<u64>().ok() < total.parse::<u64>().ok();
    if phases.contains('/') && open {
        let copy = copy_of(&plan, cache);
        if let Some((c, m)) =
            copy.and_then(|c| merged(&list, &plans::phase_list(&c)).map(|m| (c, m)))
        {
            done = m
                .iter()
                .filter(|p| p.at("state").as_str() != Some("open"))
                .count()
                .to_string();
            total = m.len().to_string();
            next = m
                .iter()
                .find(|p| p.at("state").as_str() == Some("open"))
                .map_or("-".into(), |p| p.at("name").text());
            phases = format!("{done}/{total}");
            (plist, list) = (c, m);
        }
    }
    let plj = Value::Arr(list).to_json();
    [plan, done, total, next, phases, plist, plj].join("\x1f")
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;
    use std::time::{Duration, SystemTime};

    /// item_of over these qitems lines for session sid-9 started at 1000.
    fn of(lines: &[&str], me: &str, solo: &str, host: &str) -> String {
        let q: String = lines
            .iter()
            .map(|l| l.replace(' ', "\t").replace('+', " ") + "\n")
            .collect();
        item_of(&q, "sid-9", me, solo, "1000", host)
    }

    fn here(lines: &[&str]) -> String {
        of(lines, "lab:s1", "1", "")
    }

    // Each line is written with spaces for tabs and + for a space inside a field.
    #[test]
    fn item_of_joins_by_claude_session_then_by_a_lone_tmux_session() {
        assert_eq!(here(&["queued lab:s1 - a 0"]), "moved:a moved on (queued)");
        assert_eq!(
            here(&["done lab:s2 sid-1+sid-9 a 500"]),
            "moved:a moved on (done)"
        );
        // a done item that gave its work up says how (pr_left reads it), a landed one stays done
        assert_eq!(
            here(&["done lab:s2 sid-9 a 500 - cancelled"]),
            "moved:a moved on (cancelled)"
        );
        assert_eq!(
            here(&["done lab:s2 sid-9 a 500 9 failed"]),
            "moved:a moved on (failed pr 9)"
        );
        // any other match outranks a gave-up one, whatever the order
        let retry = "moved:b moved on (running in lab:s3)";
        assert_eq!(
            here(&[
                "done lab:s2 sid-9 a 500 9 failed",
                "running lab:s3 sid-9 b 0"
            ]),
            retry
        );
        assert_eq!(
            here(&[
                "running lab:s3 sid-9 b 0",
                "done lab:s2 sid-9 a 500 9 failed"
            ]),
            retry
        );
        assert_eq!(
            here(&["done lab:s2 sid-9 a 500 9 landed"]),
            "moved:a moved on (done)"
        );
        assert_eq!(
            here(&["running lab:s2 sid-9 a 0"]),
            "moved:a moved on (running in lab:s2)"
        );
        // running here is its own; a queued item is only named as moved on
        assert_eq!(
            here(&["done lab:s2 sid-9 a 500", "running lab:s1 - b 0"]),
            "own:b"
        );
        assert_eq!(here(&["queued lab:s1 - b 0"]), "moved:b moved on (queued)");
        // the side item done, the release item running: own names the running one; two running are both named
        let side = [
            "done lab:s1 sid-9 steam-untested-reason 1500",
            "running lab:s1 sid-9 steam-beta-cut-1106 0",
        ];
        assert_eq!(here(&side), "own:steam-beta-cut-1106");
        assert_eq!(
            here(&["running lab:s1 sid-9 a 0", "running lab:s1 sid-9 b 0"]),
            "own:a,b"
        );
    }

    #[test]
    fn item_of_reads_review_below_running_and_above_moved_on() {
        assert_eq!(
            here(&["done lab:s2 sid-9 a 500", "review lab:s1 - b 0 42"]),
            "review:b pr 42"
        );
        assert_eq!(here(&["review lab:s1 - b 0"]), "review:b pr -");
        assert_eq!(
            here(&["review lab:s1 - b 0", "queued lab:s1 - c 0"]),
            "review:b pr -"
        );
        assert_eq!(
            here(&["review lab:s1 - b 0", "running lab:s1 - c 0"]),
            "own:c"
        );
    }

    #[test]
    fn item_of_never_joins_a_recycled_or_shared_tmux_session() {
        // added by hand: no session:, only this Claude session, even in a shared tmux session
        assert_eq!(
            of(&["running - sid-9 c 0"], "hub:dotfiles", "4", ""),
            "own:c"
        );
        assert_eq!(
            of(&["queued - sid-9 c 0"], "hub:dotfiles", "4", ""),
            "moved:c moved on (queued)"
        );
        assert_eq!(of(&["running - sid-8 c 0"], "hub:dotfiles", "4", ""), "-");
        // session: alone: a done item counts only when it finished after this claude started
        assert_eq!(here(&["done lab:s1 - a 500"]), "-");
        assert_eq!(here(&["done lab:s1 - a 1500"]), "moved:a moved on (done)");
        assert_eq!(of(&["queued lab:s1 - a 0"], "lab:s1", "2", ""), "-");
        assert_eq!(here(&["queued lab:s2 sid-8 a 0"]), "-");
        // an item that records its own Claude is not the next Claude's in that tmux session (ar-255)
        assert_eq!(here(&["running lab:s1 sid-1 a 0"]), "-");
        assert_eq!(
            here(&["queued lab:s1 sid-1 a 0", "done lab:s1 sid-1 b 1500"]),
            "-"
        );
    }

    #[test]
    fn item_of_leaves_an_item_on_another_host_there() {
        let h = "cachyos-x8664-main";
        // a worker's row joins its item on its own host, the holder's local row on FLEET_HOST
        assert_eq!(
            of(
                &["running lab:s1 sid-9 a 0 - - hp-victus"],
                "hp-victus@lab:s1",
                "1",
                h
            ),
            "own:a"
        );
        assert_eq!(
            of(
                &["running lab:s1 sid-9 a 0 - - cachyos-x8664-main"],
                "lab:s1",
                "1",
                h
            ),
            "own:a"
        );
        // a recycled tmux name on another machine, joined by the name alone, is no match
        assert_eq!(
            of(&["running lab:s1 - a 0 - - hp-victus"], "lab:s1", "1", h),
            "-"
        );
        assert_eq!(
            of(&["done lab:s1 - a 1500 - ok hp-victus"], "lab:s1", "1", h),
            "-"
        );
        // joined by an older session id while a newer session on the peer holds it: moved on
        let older = ["queued lab:s1 sid-9+sid-8 a 0 - - hp-victus"];
        assert_eq!(
            of(&older, "razer-laptop@lab:s1", "1", h),
            "moved:a moved on (queued)"
        );
        // still the newest claimant: a host: that differs is a name, not a hand-off
        assert_eq!(
            of(
                &["running lab:s1 sid-9 a 0 - - hp-victus"],
                "razer-laptop@lab:s1",
                "1",
                h
            ),
            "own:a"
        );
        assert_eq!(of(&["running lab:s1 sid-9 a 0"], "lab:s1", "1", h), "own:a");
    }

    #[test]
    fn chain_hold_names_an_open_after_item_of_another_session() {
        let q = concat!(
            r#"{"slug":"p2","state":"running","after":"p1 p0"}"#,
            "\n",
            r#"{"slug":"p0","state":"done"}"#,
            "\n",
            r#"{"slug":"p1","state":"queued"}"#,
            "\n",
        );
        assert_eq!(chain_hold(q, "p2", "own").as_deref(), Some("p1"));
        assert_eq!(chain_hold(q, "p2", "review").as_deref(), Some("p1"));
        // one of its own slugs holds nothing back; a done dependency is no wait
        assert_eq!(chain_hold(q, "p2,p1", "own"), None);
        let done = q.replace(r#""state":"queued""#, r#""state":"done""#);
        assert_eq!(chain_hold(&done, "p2", "own"), None);
        assert_eq!(chain_hold(q, "p2", "moved"), None);
        assert_eq!(chain_hold(q, "-", "own"), None);
    }

    #[test]
    fn dispatch_tag_reads_the_rows_own_item() {
        let items = "a\tlab: a\nb\tlab: b\n";
        assert_eq!(dispatch_tag(items, "own", "x,b"), "lab: b");
        assert_eq!(dispatch_tag(items, "review", "a"), "lab: a");
        assert_eq!(dispatch_tag(items, "moved", "a"), "-");
        assert_eq!(dispatch_tag(items, "own", "c"), "-");
    }

    #[test]
    fn handoff_of_needs_the_report_and_the_filed_ask() {
        let s = Scratch::new("items-handoff");
        let home = s.0.to_string_lossy().into_owned();
        let asks = s.0.join("asks");
        fs::create_dir_all(asks.join("dotfiles")).unwrap();
        fs::write(s.0.join("r.md"), "").unwrap();
        let items = r#"{"slug":"a","ask":"q1","report":"~/r.md"}"#;
        assert_eq!(handoff_of(items, "own:a", &asks, &home), None);
        fs::write(asks.join("dotfiles/q1.md"), "").unwrap();
        assert_eq!(
            handoff_of(items, "own:a", &asks, &home).as_deref(),
            Some("q1\t~/r.md")
        );
        assert_eq!(
            handoff_of(items, "moved:a moved on (done)", &asks, &home).as_deref(),
            Some("q1\t~/r.md")
        );
        assert_eq!(handoff_of(items, "review:a pr 3", &asks, &home), None);
        let gone = items.replace("r.md", "gone.md");
        assert_eq!(handoff_of(&gone, "own:a", &asks, &home), None);
    }

    fn touch(p: &Path, at: SystemTime) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, "").unwrap();
        fs::File::options()
            .write(true)
            .open(p)
            .unwrap()
            .set_modified(at)
            .unwrap();
    }

    #[test]
    fn row_plan_takes_the_items_own_plan_then_its_one_home() {
        let s = Scratch::new("items-plan");
        let home = s.0.join("h").to_string_lossy().into_owned();
        let store = s.0.join("store").to_string_lossy().into_owned();
        let t = SystemTime::now();
        let copy = format!("{home}/.claude/plans/a.md");
        touch(Path::new(&copy), t);
        let started = (t.duration_since(UNIX_EPOCH).unwrap().as_secs() - 60).to_string();
        // the item's own plan outranks the fallback; one older than this claude is an earlier run's
        assert_eq!(row_plan("-x,a", &started, "/f.md", &home, &store), copy);
        let late = (t.duration_since(UNIX_EPOCH).unwrap().as_secs() + 60).to_string();
        assert_eq!(row_plan("a", &late, "", &home, &store), "-");
        assert_eq!(row_plan("a", "-", "/f.md", &home, &store), "/f.md");
        // a copy reads its canonical in _live, else the one project dir that holds it, unless older
        let proj = format!("{store}/dotfiles/a.md");
        // the archived plan of that name answers when no live one does, and never before one
        let arch = format!("{store}/_archive/_live/a.md");
        touch(Path::new(&arch), t + Duration::from_secs(5));
        assert_eq!(row_plan("a", &started, "", &home, &store), arch);
        touch(Path::new(&arch), t - Duration::from_secs(5));
        touch(Path::new(&proj), t + Duration::from_secs(5));
        assert_eq!(row_plan("a", &started, "", &home, &store), proj);
        touch(
            Path::new(&format!("{store}/other/a.md")),
            t + Duration::from_secs(5),
        );
        assert_eq!(row_plan("a", &started, "", &home, &store), copy);
        let live = format!("{store}/_live/a.md");
        touch(Path::new(&live), t - Duration::from_secs(5));
        assert_eq!(row_plan("a", &started, "", &home, &store), copy);
        touch(Path::new(&live), t + Duration::from_secs(5));
        assert_eq!(row_plan("a", &started, "", &home, &store), live);
        // a link into the store is already the canonical file
        fs::remove_file(&copy).unwrap();
        std::os::unix::fs::symlink(&live, &copy).unwrap();
        assert_eq!(row_plan("a", &started, "", &home, &store), copy);
    }

    /// plan_facts for a row on another host (so no row_plan), its fields split.
    fn facts_of(plan: &Path, cache: &Path) -> Vec<String> {
        let w = ["lab", "-", "-", &plan.to_string_lossy(), "0"];
        let out = plan_facts(w, "/nohome", "/nostore", cache);
        out.split('\x1f').map(String::from).collect()
    }

    #[test]
    fn plan_facts_reads_a_finished_plan_the_archiver_moved() {
        let s = Scratch::new("items-plan-archived");
        let at = fs::canonicalize(&s.0).unwrap().join("_archive/_live/a.md");
        fs::create_dir_all(s.0.join("_live")).unwrap();
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fleet_base::test_util::write(&at, "# P\n\n## Phases\n- [x] P1 one\n- [x] P2 two\n");
        let facts = facts_of(&s.0.join("_live/a.md"), &s.0.join("c"));
        assert_eq!(facts[..3], [at.to_string_lossy().as_ref(), "2", "2"]);
        assert_eq!(facts[4], "2/2");
    }

    #[test]
    fn plan_facts_reads_a_copy_of_a_queued_plan_as_that_plan() {
        let s = Scratch::new("items-plan-facts");
        let (cache, own, named) = (s.0.join("c"), s.0.join("own.md"), s.0.join("named.md"));
        let body = |a: char, b: char| {
            format!("# P\n\n## Phases\n- [x] P1 one\n- [{a}] P2 two (#5)\n- [{b}] P3 three\n")
        };
        fleet_base::test_util::write(&own, &body(' ', ' '));
        fleet_base::test_util::write(&named, &body('x', ' '));
        let qall = |plans: &[&Path]| {
            let lines: String = plans
                .iter()
                .map(|p| format!("{{\"plan\":\"{}\"}}\n", p.display()))
                .collect();
            fleet_base::test_util::write(
                &cache.join("qall"),
                &format!("{lines}{{\"plan\":null}}\n"),
            );
            let _ = fs::remove_file(cache.join("plan_keys"));
        };
        // the one named plan with the same phase names lends its ticks and its file
        qall(&[&named]);
        let f = facts_of(&own, &cache);
        assert_eq!(
            &f[1..6],
            ["2", "3", "P3 three", "2/3", &named.to_string_lossy()]
        );
        assert!(
            f[6].contains(r#""state":"done","name":"P2 two (#5)""#),
            "{}",
            f[6]
        );
        // an item that names this plan itself, or two named copies, leave it its own
        for plans in [vec![&named, &own], vec![&named, &s.0.join("x/named.md")]] {
            if let Some(dup) = plans.get(1).filter(|p| p.ends_with("x/named.md")) {
                fleet_base::test_util::write(dup, &body('x', 'x'));
            }
            qall(&plans.iter().map(|p| p.as_path()).collect::<Vec<_>>());
            let f = facts_of(&own, &cache);
            assert_eq!(
                &f[1..6],
                ["1", "3", "P2 two (#5)", "1/3", &own.to_string_lossy()]
            );
        }
        // a missing plan has no phases and no copy
        let f = facts_of(&s.0.join("gone.md"), &cache);
        assert_eq!(&f[1..5], ["-", "-", "-", "missing"]);
    }
}
