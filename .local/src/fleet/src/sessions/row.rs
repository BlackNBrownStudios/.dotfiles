//! A row's first reads, which collect/row.rs calls in turn: the plan approval and open job it
//! waits on (row_waits), its queue item and the asks it holds (row_asks), and that item's board
//! row, carriers and landed PRs (row_item). row_asks reads the pass inputs collect writes
//! once into its cache (AskPass).

use super::facts::{self, values};
use super::pass::Pass;
use super::{handoffs, items, own_prs};
use fleet_base::json::{self, tsv_cell, Value};
use std::path::Path;

/// One row's wait facts, as its panel fields read them (collect/row.rs).
pub struct WaitRow<'a> {
    /// agent-panel's plan_mode.
    pub plan: bool,
    pub status: &'a str,
    /// The last tool call, `-` for none.
    pub doing: &'a str,
    /// host is `-`: the row is this machine's.
    pub local: bool,
    /// A local row whose session is the one close --self asks about.
    pub me: bool,
    /// A worker's row that carries the processes its worker listed (its wait).
    pub listed: bool,
    /// The transcript's open job.
    pub ojob: &'a str,
}

/// The plan approval and the open job a row waits on.
#[derive(Debug, PartialEq)]
pub struct Waits {
    /// An ExitPlanMode approval is open.
    pub plan: bool,
    /// The session is in plan mode at all.
    pub inplan: bool,
    pub ojob: String,
}

/// The row's wait: `live` is live_wait over its processes, `watched` a pgrep loop on a gate in its
/// transcript (watched_gate), `held` a tail --pid or an event_wait under its claude (self_wait).
///
/// plan_mode alone is only a mode: an idle session in it with no plan written is not waiting on
/// anyone (2026-11-06 hub/dotfiles:1 read NEEDS for an unsent draft). An approval is open only
/// while the dialog is: status waiting with ExitPlanMode as the last tool call. `doing` outlives
/// the dialog (a rejected plan leaves it), so it counts only together with waiting. The mode
/// itself still keeps the session open (the close verdict's in_plan_mode, ask 4RSfMg).
///
/// A gate or test running in the worktree is a wait whatever the transcript's open job says. A
/// worker's row reads the processes its worker listed; watched_gate and self_wait read a
/// transcript and a process tree only this machine has. close --self runs inside the session's
/// own Bash call, still open in its transcript, so a gate or test open job can be that call,
/// classed by its command: a `gh pr view` beside it read gate, handed_off refused the PR's lander,
/// and unity-core-playground-agent-24 read keep "land it" (ar-8415). Its live processes are the
/// fact (live_wait skips this pass's ancestors), and no transcript probe reads it; an agent or
/// human job is no Bash call and stays. A pgrep loop on a gate outside the claude's tree is its
/// wait (ar-2121); a transcript job that already reads gate, test or build keeps its class: the
/// probes only add the queue and marked cases, the two that outlast FLEET_SHELL_STALE_MIN (a
/// gate-run whose script text names a test line reads test in the transcript, ar-13449).
///
/// A shell waiting on itself is hung whatever the transcript's open job says: its command line
/// may read as a gate. A live gate or test process found above outranks it. An event wait (a tail
/// --pid on another process, or event_wait.rs) only names a shell the transcript could not
/// class: a gate's keeps its own; an ended loop hides none.
pub fn row_waits(
    r: &WaitRow,
    live: impl Fn() -> Option<&'static str>,
    watched: impl Fn() -> Option<&'static str>,
    held: impl Fn() -> Option<&'static str>,
) -> Waits {
    let plan = r.plan && r.status == "waiting" && r.doing.starts_with("ExitPlanMode");
    let mut ojob = r.ojob.to_string();
    let mut found: Option<&str> = None;
    if r.me && matches!(r.ojob, "gate" | "test") {
        found = live();
        ojob = found.unwrap_or("none").to_string();
    }
    let shell = r.status == "shell";
    let classed = matches!(ojob.as_str(), "gate" | "test" | "build");
    if (r.local || r.listed)
        && shell
        && found.is_none()
        && (classed || matches!(ojob.as_str(), "jobs" | "none"))
    {
        found = live();
        if found.is_none() && !classed && r.local && !r.me {
            found = watched();
        }
        if classed && !matches!(found, Some("queue" | "marked")) {
            found = None;
        }
        if let Some(k) = found {
            ojob = k.to_string();
        }
    }
    if r.local && shell && ojob != "agent" && matches!(found, None | Some("ended")) {
        found = held().filter(|k| *k != "wait" || matches!(ojob.as_str(), "jobs" | "none"));
        if let Some(k) = found {
            ojob = k.to_string();
        }
    }
    Waits {
        plan,
        inplan: r.plan,
        ojob,
    }
}

/// The pass inputs collect's sources step writes once into its cache for every row's row_asks; a file
/// that is missing reads empty.
pub struct AskPass {
    /// pending_asks' lines.
    pub pending: String,
    /// The queue items not done, JSON lines.
    pub live: String,
    /// `<ask id>\t<the holding item's sessions>` per ask: tag of a live item (qheld).
    pub held: String,
    /// The doc+ask items that filed their report and ask, JSON lines (qhand).
    pub hand: String,
    /// item_of's item lines (qitems).
    pub items: String,
    /// The local agent-panel rows, JSON lines.
    pub panel: String,
    /// heavy_panes' `<server>/<pane>` lines.
    pub heavy: String,
}

impl AskPass {
    pub fn read(cache: &Path) -> AskPass {
        let r = |name: &str| {
            std::fs::read(cache.join(name))
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .unwrap_or_default()
        };
        AskPass {
            pending: r("pending"),
            live: r("qlive"),
            held: r("qheld"),
            hand: r("qhand"),
            items: r("qitems"),
            panel: r("panel"),
            heavy: r("heavy"),
        }
    }
}

/// One row, as row_asks reads it.
pub struct AskRow<'a> {
    /// `[host@]server/session:window`.
    pub target: &'a str,
    pub pane: &'a str,
    pub local: bool,
    pub sid: &'a str,
    /// `[host@]server:tmux session`, item_of's join.
    pub me: &'a str,
    /// The claude's start epoch, `-` for none.
    pub started: &'a str,
}

/// The row's queue item and the asks it holds.
#[derive(Debug, PartialEq)]
pub struct Asks {
    /// item_of's answer, or the moved: line of a doc+ask item that handed its work over.
    pub item: String,
    /// Every ask this session or its item holds, a handed one included.
    pub own: usize,
    /// Those still its own, in order.
    pub ids: Vec<String>,
    /// The pane is one fleet-assess reads as heavy.
    pub heavy: bool,
    /// How many of `ids` are parked.
    pub parked: usize,
    /// How many of `ids`, not parked, a session outside the item filed (outside_of).
    pub outside: usize,
    /// `<slug>=<ask id>` of each item running here that waits on one of `ids` (asks_waited).
    pub waited: Vec<String>,
}

/// `s` without its last `:<segment>` (bash `${s%:*}`).
fn but_last(s: &str) -> &str {
    s.rsplit_once(':').map_or(s, |(a, _)| a)
}

fn ids(text: &str) -> Vec<String> {
    fleet_base::text::records(text)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

/// The row's item (item_of, joined with `solo`, the claudes in its tmux session) and its asks.
/// Every ask this session filed and nobody answered (`own`), the ones a queue item carries on
/// included, and those filed for its item or by its earlier sessions (item_asks): the session may close (bucket), and the
/// close verdict says whether its window must stay open for the answer (the close step "its own
/// asks are its only blockers"). `ids` are those still its own, held_asks' too: a live item that
/// took one over carries it (handed_asks, ar-764), and a doc+ask item's ask is its deliverable,
/// not its open question (handoff_of), so its item reads moved on. The ids sort as `sort -u` did,
/// by the locale's collation. `asks` is the asks store root.
pub fn row_asks(p: &AskPass, r: &AskRow, asks: &Path, host: &str, home: &str) -> Asks {
    let key = but_last(r.target);
    let solo = values(&p.panel)
        .iter()
        .filter_map(|v| v.at("target").as_str())
        .filter(|t| but_last(t) == key)
        .count();
    let mut item = items::item_of(&p.items, r.sid, r.me, &solo.to_string(), r.started, host);
    let held = ids(&facts::held_asks(&p.pending, &p.live, &item));
    let mut own = ids(&facts::asks_for(&p.pending, r.sid));
    own.extend(ids(&facts::item_asks(
        &p.pending, &p.live, &item, r.sid, &p.panel,
    )));
    own.extend(held.iter().cloned());
    own.sort_by(|a, b| fleet_base::ere::collate(a, b));
    own.dedup();
    let handed = ids(&facts::handed_asks(&p.pending, &p.held, r.sid));
    let mut ids: Vec<String> = own
        .iter()
        .filter(|a| !handed.contains(*a) || held.contains(*a))
        .cloned()
        .collect();
    let server = r.target.split('/').next().unwrap_or("");
    let pane = format!("{server}/{}", r.pane);
    let heavy =
        r.local && !r.pane.is_empty() && fleet_base::text::records(&p.heavy).any(|l| l == pane);
    let ran = item.clone(); // the handoff below rewrites `item` to moved:, which names no runs
    if let Some(line) = items::handoff_of(&p.hand, &item, asks, home) {
        let (ask, doc) = line.split_once('\t').unwrap_or((&line, ""));
        if !ask.is_empty() {
            ids.retain(|a| a != ask);
            let rest = item.split_once(':').map_or(item.as_str(), |(_, r)| r);
            let rest = rest.split(' ').next().unwrap_or("");
            let doc = doc.rsplit('/').next().unwrap_or(doc);
            item = format!("moved:{rest} handed off its doc {doc} and ask {ask}");
        }
    }
    let parked = facts::parked_of(&p.pending, &ids.join(","));
    let outside = facts::outside_of(&p.pending, &p.live, &ran, r.sid, &ids);
    let waited = facts::asks_waited(&p.pending, &p.live, &item, &ids);
    Asks {
        item,
        own: own.len(),
        ids,
        heavy,
        parked,
        outside,
        waited,
    }
}

/// One row, as row_item reads it.
pub struct ItemRow<'a> {
    /// row_asks' item.
    pub item: &'a str,
    /// Its comma list of slugs, `-` for none.
    pub slugs: &'a str,
    pub sid: &'a str,
    /// `[host@]server:tmux session`.
    pub me: &'a str,
}

/// The facts of a row's item, each `-` for none.
#[derive(Debug, PartialEq)]
pub struct ItemFacts {
    /// own, moved or review.
    pub rel: String,
    /// Its first slug.
    pub slug: String,
    /// The board row it came from.
    pub row: String,
    /// Who started it.
    pub by: String,
    pub carried: String,
    pub landers: String,
    /// The `#N` list of the session's merged PRs.
    pub landed: String,
    /// Where a moved item went, item_of's `moved on (<at>)`: `queued`, `done`, `running in <s>`.
    pub at: String,
}

/// Where item_of's `moved:<slug> moved on (<at>)` says the item went; `-` for any other relation.
fn moved_at(item: &str) -> String {
    item.rsplit_once(" moved on (")
        .map_or("-".into(), |(_, at)| {
            none(at.strip_suffix(')').unwrap_or(at).to_string())
        })
}

fn none(s: String) -> String {
    if s.is_empty() {
        "-".into()
    } else {
        s
    }
}

/// The words of a space-separated field, `.f // "" | split(" ")` with the empty ones dropped.
fn spaced<'a>(v: &'a Value, key: &str) -> Vec<&'a str> {
    let s = v.at(key).as_str().unwrap_or("");
    s.split(' ').filter(|w| !w.is_empty()).collect()
}

/// The session's merged PRs from session_prs' JSON when one merged and every state is known and
/// none open; `None` when the JSON cannot be read.
fn merged_named(prs: &Value) -> String {
    let all = prs.items();
    let closed = all
        .iter()
        .all(|p| p.at("state").truthy() && p.at("state").as_str() != Some("OPEN"));
    let merged: Vec<String> = all
        .iter()
        .filter(|p| p.at("state").as_str() == Some("MERGED"))
        .map(|p| format!("#{}", p.at("number").text()))
        .collect();
    if closed && !merged.is_empty() {
        merged.join(",")
    } else {
        "-".into()
    }
}

/// A landed item's (outcome landed) merged PRs. A PR that another PR replaced is closed, so the
/// transcript names only the closed one while agent-land records the PR that merged on the item
/// (ar-1324: ucp-342 #2166 closed, #2178 merged, 2026-11-10, read STALLED). The item is this session's by item_of's join. pr: and merged: are
/// lists in step; a merged: shorter than pr: cannot say which PR lacks its merge (agent-land
/// settle_prior), so it names none.
fn item_landed(queue: &[Value], slug: &str, sid: &str, me: &str) -> String {
    let mut out = Vec::new();
    for it in queue.iter().filter(|v| {
        v.at("slug").as_str() == Some(slug) && v.at("outcome").as_str() == Some("landed")
    }) {
        let ss = spaced(it, "sessions");
        let mine =
            ss.contains(&sid) || (ss.is_empty() && it.at("session").as_str().unwrap_or("") == me);
        let (prs, merged) = (spaced(it, "pr"), spaced(it, "merged"));
        if mine && merged.len() >= prs.len() {
            out.extend(
                prs.iter()
                    .map(|p| format!("#{}", p.rsplit('#').next().unwrap_or(p))),
            );
        }
    }
    none(out.join(","))
}

/// Who started the session of item `it`: its `by`, or `-`. A requeue takes the item's origin, so the window it
/// moved from reads `last_by`, who started the run it left.
fn starter(it: &Value, rel: &str) -> String {
    let last = match rel {
        "moved" => it.at("last_by"),
        _ => &Value::Null,
    };
    none(tsv_cell(it.or("by", last)).unwrap_or_default())
}

/// The row's item facts over `q`, its slice of the queue (q_row), and `prs`, session_prs' JSON.
/// The board row is the item's `row:`, else its `from: board:<row>`. The
/// landed PRs are the transcript's merged ones (merged_named), else, for a moved item with none
/// open and every state known, the item's own (item_landed).
pub fn row_item(p: &Pass, q: &str, prs: &str, r: &ItemRow, now: i64) -> ItemFacts {
    let prs = json::parse(prs);
    let mut f = ItemFacts {
        rel: "-".into(),
        slug: "-".into(),
        row: "-".into(),
        by: "-".into(),
        carried: "-".into(),
        landers: "-".into(),
        landed: prs.as_ref().map_or("-".into(), merged_named),
        at: "-".into(),
    };
    let Some((rel, _)) = r
        .item
        .split_once(':')
        .filter(|(k, _)| matches!(*k, "own" | "moved" | "review"))
    else {
        return f;
    };
    let queue = values(q);
    let first = |slug: &str| queue.iter().find(|v| v.at("slug").as_str() == Some(slug));
    f.rel = rel.into();
    f.slug = r.slugs.split(',').next().unwrap_or("").into();
    f.at = moved_at(r.item);
    if let Some(it) = first(&f.slug) {
        let from = it.at("from").as_str().unwrap_or("");
        let row = match it.at("row") {
            v if v.truthy() => tsv_cell(v).unwrap_or_default(),
            _ => from.strip_prefix("board:").unwrap_or("").to_string(),
        };
        f.row = none(row);
        f.by = starter(it, rel);
    }
    f.carried = own_prs::session_carried(p, q, [r.sid, r.item, r.me, r.slugs], now);
    if rel == "own" {
        f.landers = handoffs::item_landers(q, r.slugs);
    }
    let known = prs.as_ref().is_some_and(|v| {
        v.items()
            .iter()
            .all(|p| p.at("state").truthy() && p.at("state").as_str() != Some("OPEN"))
    });
    if f.landed == "-" && rel == "moved" && known {
        f.landed = item_landed(&queue, &f.slug, r.sid, r.me);
    }
    f
}

#[cfg(test)]
mod tests {
    use super::super::fills::tests::{pass, sync};
    use super::*;
    use fleet_base::test_util::Scratch;

    fn row<'a>(status: &'a str, ojob: &'a str) -> WaitRow<'a> {
        WaitRow {
            plan: false,
            status,
            doing: "-",
            local: true,
            me: false,
            listed: false,
            ojob,
        }
    }

    fn job(
        r: &WaitRow,
        live: Option<&'static str>,
        watched: Option<&'static str>,
        held: Option<&'static str>,
    ) -> String {
        row_waits(r, || live, || watched, || held).ojob
    }

    #[test]
    fn a_plan_approval_is_open_only_while_its_dialog_waits() {
        let mut r = row("waiting", "-");
        r.plan = true;
        r.doing = "ExitPlanMode";
        let w = row_waits(&r, || None, || None, || None);
        assert!(w.plan && w.inplan);
        r.status = "idle";
        let w = row_waits(&r, || None, || None, || None);
        assert!(
            !w.plan && w.inplan,
            "a rejected plan leaves doing; the mode stays"
        );
    }

    #[test]
    fn a_live_process_watched_gate_and_self_wait_name_the_job_in_their_order() {
        let r = row("shell", "jobs");
        assert_eq!(job(&r, Some("test"), Some("queue"), Some("hung")), "test");
        assert_eq!(job(&r, None, Some("queue"), None), "queue");
        assert_eq!(job(&r, None, None, Some("hung")), "hung");
        assert_eq!(
            job(&r, None, Some("ended"), Some("hung")),
            "hung",
            "an ended loop hides none"
        );
        assert_eq!(
            job(&r, None, Some("ended"), Some("wait")),
            "ended",
            "an event wait names only a shell no probe classed"
        );
        // a transcript gate keeps its class: the probes only add the queue case
        let g = row("shell", "gate");
        assert_eq!(job(&g, Some("test"), None, None), "gate");
        assert_eq!(job(&g, Some("queue"), None, None), "queue");
        assert_eq!(
            job(&g, None, Some("queue"), Some("wait")),
            "gate",
            "no transcript probe, an event wait names no gate"
        );
        assert_eq!(job(&g, None, None, Some("hung")), "hung");
        // ar-13449: a gate-run mark outranks the transcript's class and the event wait below it
        for class in ["jobs", "none", "gate", "test", "build"] {
            let r = row("shell", class);
            assert_eq!(
                job(&r, Some("marked"), None, Some("wait")),
                "marked",
                "{class}"
            );
        }
        for class in ["test", "build"] {
            let r = row("shell", class);
            assert_eq!(job(&r, Some("gate"), Some("queue"), Some("wait")), class);
        }
        // an agent job is no shell; a worker row reads only its listed processes
        assert_eq!(
            job(&row("shell", "agent"), Some("test"), None, Some("hung")),
            "agent"
        );
        let mut w = row("shell", "none");
        w.local = false;
        assert_eq!(
            job(&w, Some("gate"), Some("queue"), Some("hung")),
            "none",
            "nothing listed"
        );
        w.listed = true;
        assert_eq!(job(&w, Some("gate"), Some("queue"), Some("hung")), "gate");
        assert_eq!(job(&w, None, Some("queue"), Some("hung")), "none");
    }

    #[test]
    fn close_self_reads_its_own_open_gate_by_its_processes_never_its_transcript() {
        // ar-8415: the gate open job was close --self's own Bash call
        let mut r = row("shell", "gate");
        r.me = true;
        assert_eq!(job(&r, None, Some("queue"), None), "none");
        assert_eq!(job(&r, Some("test"), Some("queue"), None), "test");
        let mut idle = row("idle", "test");
        idle.me = true;
        assert_eq!(job(&idle, None, None, Some("hung")), "none");
        // a subagent makes no Bash call, so it is never the asking one: it stays
        let mut agent = row("busy", "agent");
        agent.me = true;
        assert_eq!(job(&agent, None, None, None), "agent");
    }

    fn ask_pass() -> AskPass {
        AskPass {
            pending: "sid-me\tA1\t\nsid-me\tH1\t\nsid-old\tO1\t2999-01-01T00:00:00Z\nsid-x\tT1\t\nsid-me\tD1\t\n".into(),
            live: concat!(
                r#"{"slug":"it","state":"running","tags":"ask:T1=yes","sessions":"sid-old sid-me"}"#,
                "\n"
            )
            .into(),
            held: "H1\tsid-me sid-y\n".into(),
            hand: String::new(),
            items: "running\t-\tsid-old sid-me\tit\t0\t-\t-\t-\n".into(),
            panel: concat!(
                r#"{"target":"hub/dotfiles:1","session_id":"sid-me"}"#,
                "\n",
                r#"{"target":"hub/dotfiles:2","session_id":"sid-2"}"#,
                "\n"
            )
            .into(),
            heavy: "hub/%3\n".into(),
        }
    }

    fn ask_row<'a>() -> AskRow<'a> {
        AskRow {
            target: "hub/dotfiles:1",
            pane: "%3",
            local: true,
            sid: "sid-me",
            me: "hub:dotfiles",
            started: "-",
        }
    }

    #[test]
    fn a_rows_asks_are_its_own_its_items_and_its_held_ones_less_those_handed_on() {
        let s = Scratch::new("row-asks");
        let a = row_asks(&ask_pass(), &ask_row(), &s.0, "", "/home/x");
        assert_eq!(a.item, "own:it");
        assert_eq!(
            a.ids,
            ["A1", "D1", "O1", "T1"],
            "H1 is handed on; sorted, each once"
        );
        assert_eq!((a.own, a.parked, a.heavy), (5, 1, true));
        assert_eq!(a.outside, 1, "T1, which sid-x filed");
        assert_eq!(a.waited, ["it=A1"], "a run of its own posted it");
        let mut r = ask_row();
        r.local = false;
        assert!(
            !row_asks(&ask_pass(), &r, &s.0, "", "/home/x").heavy,
            "a worker's pane is never this machine's heavy one"
        );
    }

    #[test]
    fn a_doc_and_ask_item_that_filed_both_hands_its_ask_over_and_moves_on() {
        let s = Scratch::new("row-handoff");
        let doc = s.0.join("report.md");
        std::fs::write(&doc, "x").unwrap();
        std::fs::create_dir_all(s.0.join("asks/dotfiles")).unwrap();
        std::fs::write(s.0.join("asks/dotfiles/D1.md"), "id: D1\n").unwrap();
        let mut p = ask_pass();
        p.hand = format!(
            "{{\"slug\":\"it\",\"ask\":\"D1\",\"report\":\"{}\"}}\n",
            doc.display()
        );
        let a = row_asks(&p, &ask_row(), &s.0.join("asks"), "", "/home/x");
        assert_eq!(a.item, "moved:it handed off its doc report.md and ask D1");
        assert_eq!(a.ids, ["A1", "O1", "T1"]);
        assert_eq!(a.own, 5, "the count of its own asks keeps the handed one");
        // O1 unparked is still its earlier run's ask, never an outside one: only T1 is
        p.pending = p.pending.replace("2999-01-01T00:00:00Z", "");
        let a = row_asks(&p, &ask_row(), &s.0.join("asks"), "", "/home/x");
        assert_eq!((a.ids.len(), a.parked, a.outside), (3, 0, 1));
    }

    #[test]
    fn an_items_row_starter_and_landers_come_from_its_queue_slice() {
        let s = Scratch::new("row-item");
        let c = s.0.to_string_lossy().into_owned();
        let ss = sync(&s.0, "echo '[]'");
        let p = pass(&c, &ss);
        let q = concat!(
            r#"{"slug":"a-1","state":"running","from":"board:ar-9","by":"dispatch","pr_owner":"land","sessions":"sid-me"}"#,
            "\n",
            r#"{"slug":"b","state":"running","row":"ar-2"}"#,
            "\n"
        );
        let r = ItemRow {
            item: "own:a-1,b",
            slugs: "a-1,b",
            sid: "sid-me",
            me: "hub:dotfiles",
        };
        let f = row_item(&p, q, "[]", &r, 0);
        assert_eq!((f.rel.as_str(), f.slug.as_str()), ("own", "a-1"));
        assert_eq!((f.row.as_str(), f.by.as_str()), ("ar-9", "dispatch"));
        assert_eq!(f.landers, "a-1");
        assert_eq!(f.landed, "-");
        let lane = ItemRow {
            item: "own:b",
            slugs: "b",
            ..r
        };
        let f = row_item(&p, q, "[]", &lane, 0);
        assert_eq!((f.row.as_str(), f.by.as_str()), ("ar-2", "-"));
        let f = row_item(
            &p,
            q,
            "[]",
            &ItemRow {
                item: "-",
                slugs: "-",
                ..r
            },
            0,
        );
        assert_eq!((f.rel.as_str(), f.carried.as_str()), ("-", "-"));
    }

    #[test]
    fn a_window_whose_item_went_back_to_the_queue_reads_who_started_the_run_it_left() {
        let it = json::parse(r#"{"slug":"m","state":"queued","last_by":"dispatch"}"#).unwrap();
        assert_eq!(starter(&it, "moved"), "dispatch");
        // NEGATIVE CONTROL: the session that takes the item next is not that run.
        assert_eq!(starter(&it, "own"), "-");
    }

    #[test]
    fn a_moved_items_landed_prs_count_only_when_every_pr_is_known_and_merged_in_step() {
        let s = Scratch::new("row-landed");
        let c = s.0.to_string_lossy().into_owned();
        let ss = sync(&s.0, "echo '[]'");
        let p = pass(&c, &ss);
        // ar-1324: the transcript names only the closed PR; the item records the one that merged
        let q = concat!(
            r#"{"slug":"m","outcome":"landed","sessions":"sid-me","pr":"o/r#2166 o/r#2178","merged":"x y"}"#,
            "\n",
            r#"{"slug":"m","outcome":"landed","session":"hub:dotfiles","pr":"o/r#7","merged":"z"}"#,
            "\n",
            r#"{"slug":"m","outcome":"landed","sessions":"sid-me","pr":"o/r#8 o/r#9","merged":"z"}"#,
            "\n"
        );
        let r = ItemRow {
            item: "moved:m moved on (done)",
            slugs: "m",
            sid: "sid-me",
            me: "hub:dotfiles",
        };
        let closed = r#"[{"number":2166,"state":"CLOSED"}]"#;
        assert_eq!(row_item(&p, q, closed, &r, 0).landed, "#2166,#2178,#7");
        let open = r#"[{"number":2166,"state":"OPEN"}]"#;
        assert_eq!(row_item(&p, q, open, &r, 0).landed, "-");
        let unknown = r#"[{"number":2166,"state":null}]"#;
        assert_eq!(row_item(&p, q, unknown, &r, 0).landed, "-");
        let merged = r#"[{"number":5,"state":"MERGED"},{"number":6,"state":"CLOSED"}]"#;
        assert_eq!(
            row_item(&p, q, merged, &r, 0).landed,
            "#5",
            "the transcript's merged PRs come first"
        );
        let own = ItemRow { item: "own:m", ..r };
        assert_eq!(
            row_item(&p, q, closed, &own, 0).landed,
            "-",
            "only a moved item's record"
        );
        assert_eq!(row_item(&p, q, closed, &r, 0).at, "done");
        assert_eq!(row_item(&p, q, closed, &own, 0).at, "-");
        // ar-10637: a moved item back in the queue says so, for the requeued close step
        let requeued = ItemRow {
            item: "moved:m moved on (queued)",
            ..r
        };
        assert_eq!(row_item(&p, q, closed, &requeued, 0).at, "queued");
        let elsewhere = ItemRow {
            item: "moved:m moved on (running in hub:x)",
            ..r
        };
        assert_eq!(
            row_item(&p, q, closed, &elsewhere, 0).at,
            "running in hub:x"
        );
    }
}
