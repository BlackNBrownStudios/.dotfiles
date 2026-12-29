//! The board rows and plan phases a landing closes: which they are, read before the merge, and each closed or said
//! after it. The PR is merged by then, so a row step that fails is a line with the command, never a failed landing.

use std::process::Command;

use super::{Gate, Land};
use crate::json::{self, Value};
use crate::land::gate::ctx::{opt, run};
use crate::land::gate::fail;
use crate::land::plumb::lastline;
use crate::plans;
use crate::queue::owners::task_plan_phases;
use crate::queue::planscan::{expand_home, realpath_m};
use crate::queue::rowverbs::row_id as is_row_id;
use crate::queue::writers::row_id;

/// How far back a returned item of a row is looked for.
const RETURNED_DAYS: &str = "30d"; // mechanism: a stranded PR is adopted within days of its item's return
/// Reaches every close the done feed keeps, the version notes included.
const DONE_DAYS: &str = "3650"; // mechanism: all of it
/// close-merged's exits that are a row's own, said in its line; past it the verb itself failed.
const ROW_EXITS: i32 = 5; // mechanism: queue/closerows.rs

/// A row on a notes board.
#[derive(Clone, Default)]
pub(super) struct Row {
    pub prof: String,
    pub board: String,
    pub lane: String,
    pub key: String,
    /// Where the item's record had it, when the board has it elsewhere.
    pub moved: String,
}

impl Row {
    /// `[--profile <p>] ptask <board> [--owner agent]`.
    pub fn sheet(&self) -> Vec<&str> {
        let mut w = Vec::new();
        if !self.prof.is_empty() {
            w.extend(["--profile", &self.prof]);
        }
        w.extend(["ptask", &self.board]);
        if self.lane == "agent" {
            w.extend(["--owner", "agent"]);
        }
        w
    }

    /// `notes` run on the row's sheet with TAIL.
    fn notes(&self, tail: &[&str]) -> (i32, String) {
        notes(&[&self.sheet()[..], tail].concat())
    }

    /// `<board>:<key>`.
    pub fn id(&self) -> String {
        format!("{}:{}", self.board, self.key)
    }

    /// The row of a `notes board --json` feed's record.
    fn of(v: &Value) -> Row {
        let s = |k: &str| v.str_at(k).to_string();
        Row {
            prof: s("profile"),
            board: s("project"),
            lane: s("owner"),
            key: s("id"),
            moved: String::new(),
        }
    }
}

/// The row of an item returned unfinished that this PR lands part of.
pub(super) struct PartRow {
    row: Row,
    /// That item's slug.
    back: String,
    /// The row's details note this PR already.
    noted: bool,
}

/// `notes <args>` run: its exit, stdout and stderr. A test's held script answers it in place (test_util::calls), so a
/// landing under test never writes a real board.
fn notes_ran(args: &[&str]) -> (i32, String, String) {
    #[cfg(test)]
    if let Some(r) = crate::test_util::calls::answer("notes", &crate::call::strs(args)) {
        return (r.rc, r.out, r.err);
    }
    run(Command::new("notes").args(args))
}

/// `notes <args>`: its exit and both streams.
pub(super) fn notes(args: &[&str]) -> (i32, String) {
    let (rc, out, err) = notes_ran(args);
    let both = [out, err]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    (rc, both)
}

/// The line a close-merged of IDS that exited RC adds: none for a row's own exit, which its line already says; past
/// those the verb itself failed, so each row is left to close by hand.
pub(super) fn close_failed(rc: i32, ids: &[String]) -> Option<String> {
    (rc > ROW_EXITS).then(|| {
        format!(
            "rows: agent-queue close-merged failed (exit {rc}); close by hand: {}",
            ids.join(" ")
        )
    })
}

/// `notes board --json <args>` read, None when it failed.
pub(super) fn board(args: &[&str]) -> Option<Value> {
    let words: Vec<&str> = ["board", "--json"].iter().chain(args).copied().collect();
    let (rc, out, _) = notes_ran(&words);
    (rc == 0).then(|| json::parse(&out)).flatten()
}

/// The one row of FEED that KEEP takes; None for none, or two.
fn one(feed: &Value, keep: impl Fn(&Value) -> bool) -> Option<&Value> {
    let mut hits = feed.at("rows").items().iter().filter(|r| keep(r));
    hits.next().filter(|_| hits.next().is_none())
}

/// The id token of the marker that ends a row's line, on the first line of OUT that has one.
fn marker_id(out: &str) -> Option<&str> {
    out.lines().find_map(|l| {
        let mark = &l[l.rfind("<!--")? + 4..];
        mark.split_whitespace()
            .rev()
            .find_map(|w| w.strip_prefix("id:"))
            .filter(|id| !id.is_empty())
    })
}

/// The live plan approved for board row ID or for ITEM: `_live/<id>.md`, `_live/<item>.md`, or one the approval ledger
/// names whose title opens with the id. None unless it is exactly one, still open.
fn plan_for_row(store: &str, id: &str, item: &str, home: &str) -> Option<String> {
    let (id, item) = (id.to_lowercase(), item.to_lowercase());
    let live = format!("{store}/_live");
    let plain = |s: &&String| {
        s.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
            && s.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
    };
    let mut found: Vec<String> = [&id, &item]
        .into_iter()
        .filter(plain)
        .map(|n| format!("{live}/{n}.md"))
        .collect();
    let code = id.split_once('-').is_some_and(|(c, n)| {
        !c.is_empty()
            && c.bytes().all(|b| b.is_ascii_alphanumeric())
            && !n.is_empty()
            && n.bytes().all(|b| b.is_ascii_digit())
    });
    if code {
        let ledger = crate::var_or("PLAN_LEDGER", &format!("{store}/approved.jsonl"));
        let head = format!("# {id}");
        let titled = |f: &String| {
            let title = plans::read(f).and_then(|t| {
                t.lines()
                    .find(|l| l.starts_with("# "))
                    .map(str::to_lowercase)
            });
            title.is_some_and(|t| {
                let rest = t.strip_prefix(&head).map(|r| r.chars().next());
                rest.is_some_and(|c| {
                    c.is_none_or(|c| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'))
                })
            })
        };
        let named = json::values(&std::fs::read_to_string(ledger).unwrap_or_default());
        let named = named
            .iter()
            .filter_map(|v| v.str_at("plan").rsplit('/').next())
            .filter(|b| !b.is_empty());
        found.extend(named.map(|b| format!("{live}/{b}")).filter(titled));
    }
    let real = found
        .iter()
        .filter_map(|f| std::fs::canonicalize(f).ok())
        .filter(|p| p.is_file());
    let mut real: Vec<String> = real.map(|p| p.display().to_string()).collect();
    real.sort();
    real.dedup();
    real.retain(|f| {
        plans::pointer(f, home).is_none() && !plans::superseded(f) && !open_phases(f).is_empty()
    });
    match &real[..] {
        [f] => Some(f.clone()),
        _ => None,
    }
}

fn open_phases(plan: &str) -> Vec<String> {
    let list = plans::phase_list(plan);
    list.iter()
        .filter(|p| p.str_at("state") == "open")
        .map(|p| p.str_at("name").to_string())
        .collect()
}

/// The set arguments that name ROW's lane and profile on an item.
pub(super) fn lane_words(r: &Row) -> Vec<String> {
    [("owner=", &r.lane), ("profile=", &r.prof)]
        .iter()
        .map(|(k, v)| opt(k, v))
        .filter(|w| !w.is_empty())
        .collect()
}

impl Land {
    /// The item's row, as its record names it; None for an item with none.
    pub(super) fn set_row(&mut self) {
        let row = self.c.of("row");
        let (board, key) = row.split_once(':').unwrap_or((&row, ""));
        let lane = self.c.of("owner");
        self.row = (!row.is_empty()).then(|| Row {
            prof: self.c.of("profile"),
            board: board.into(),
            lane: if lane.is_empty() {
                "agent".into()
            } else {
                lane
            },
            key: key.into(),
            moved: String::new(),
        });
    }

    /// The PR as a proof names it.
    fn pr_name(&self) -> &str {
        if self.c.pr_ref.is_empty() {
            &self.c.pr
        } else {
            &self.c.pr_ref
        }
    }

    /// The notes words that close the item's row, None for an item with no row. The proof is the PR, by repo when its
    /// URL names one, so the graph joins it with no project lookup, and, once proven, the merge commit.
    pub(super) fn board_cmd(&self) -> Option<Vec<String>> {
        let row = self.row.as_ref()?;
        let merged = opt(" commit:", json::head(&self.oid, 12));
        let proof = format!("pr:{}{merged}", self.pr_name());
        Some(crate::call::strs(
            &[&row.sheet()[..], &["done", &row.key, "--proof", &proof]].concat(),
        ))
    }

    fn part_note(&self) -> String {
        format!("PR {} landed part of this; check the goal", self.c.pr_ref)
    }

    /// The newest done item of the last RETURNED_DAYS naming ROW when it was returned unfinished and is not this one. A
    /// read that fails is none: the row is linked as before.
    fn returned_last(&self, row: &str) -> Option<String> {
        let keys = "slug,row,status,end_reason,finished";
        let r = self.c.aq(&[
            "list",
            "--json",
            "--keys",
            keys,
            "--state",
            "done",
            "--since",
            RETURNED_DAYS,
        ]);
        let items = json::values(&r.out);
        let of_row = items
            .iter()
            .filter(|i| i.str_at("row").eq_ignore_ascii_case(row));
        let last = of_row.max_by(|a, b| a.str_at("finished").cmp(b.str_at("finished")))?;
        let returned =
            last.str_at("status") == "cancelled" && last.str_at("end_reason") == "returned";
        (returned && last.str_at("slug") != self.c.item).then(|| last.str_at("slug").to_string())
    }

    /// An item with no row links the row its PR body's "Task: <id>" line names, when that id is one open row on the
    /// boards, so the row closes on landing (ar-4231). An id that is one closed row is recorded as the item's row and
    /// left closed, so the release that ships the PR names the row it did: adopt-prs landed five PRs of dropped rows
    /// with no row, and `hub releases check` named each (ar-5591). An id that is no row links nothing and says so. An
    /// item already done links nothing: its board step leaves the row to its closing PR.
    ///
    /// The stranded-PR sweep's item (`from: auto:adopt`, with an outbox row of its own or none) never links an open row
    /// whose last item was returned unfinished: the PR it lands is only part of that goal, so the row goes back to open
    /// with the PR noted once it merges (reopen_part_row), not closed nor left started (ar-10399).
    // gate: none
    pub(super) fn link_task_row(&mut self) -> Gate {
        let sweep = self.c.of("from") == "auto:adopt";
        if !self.c.done_as.is_empty() || self.row.is_some() && !sweep {
            return Ok(());
        }
        let body = self.c.body.replace('\r', "");
        let task = body
            .lines()
            .find_map(|l| l.trim_start().strip_prefix("Task:"))
            .unwrap_or("");
        let id = task.split_whitespace().next().unwrap_or("").to_string();
        if id.is_empty() || id == row_id(&self.c.of("row")) {
            return Ok(());
        }
        let Some(feed) = board(&[]) else {
            if self.row.is_none() {
                println!("item-row: notes board --json failed, so Task: {id} is not linked");
            }
            return Ok(());
        };
        let Some(hit) = one(&feed, |r| r.str_at("id") == id) else {
            return if self.row.is_none() {
                self.record_closed_row(&id)
            } else {
                Ok(())
            };
        };
        let row = Row::of(hit);
        if let Some(back) = sweep.then(|| row.id()).and_then(|r| self.returned_last(&r)) {
            let note = self.part_note();
            println!("item-row: Task: {id} is the row of {back}, returned unfinished, so it is not linked: once #{} merges it goes back to open with \"{note}\"", self.c.pr);
            let noted = hit
                .at("details")
                .items()
                .iter()
                .any(|d| d.as_str() == Some(&note));
            self.part_row = Some(PartRow { row, back, noted });
            return Ok(());
        }
        if self.row.is_some() {
            return Ok(());
        }
        // link, not set row=: it marks the row taken now, so a landing that stops short (a conflict) leaves no open row
        // for a promote to queue a second item on (ar-6521).
        let words = lane_words(&row);
        let id = row.id();
        let mut args = vec!["link", self.c.item.as_str(), &id];
        args.extend(words.iter().map(String::as_str));
        // gate: none
        self.c
            .aq_do(&args)
            .or_else(|e| fail("item", format!("linking row {id}: {e}")))?;
        self.item_again()?;
        self.set_row();
        println!("item-row: linked {id} from the body's Task: line");
        Ok(())
    }

    /// link_task_row's closed case, a done or dropped row; a dup-closed one is a row nobody worked, so it is left
    /// unlinked. The row stays closed: set, not link, which would mark it run; the board step then finds it already
    /// closed.
    // gate: none
    fn record_closed_row(&mut self, id: &str) -> Gate {
        let (rc, text) = notes(&["board", "--json", "--id", id]);
        if rc != 0 {
            println!(
                "item-row: notes board --json --id {id} failed ({}), so Task: {id} is not linked",
                lastline(&text)
            );
            return Ok(());
        }
        let feed = json::parse(&text).unwrap_or(Value::Null);
        let Some(hit) = one(&feed, |r| {
            r.str_at("state") != "open" && r.str_at("dup").is_empty()
        }) else {
            println!("item-row: Task: {id} is not one open row, nor one done or dropped row, on any board, left unlinked");
            return Ok(());
        };
        let row = Row {
            key: id.to_string(),
            ..Row::of(hit)
        };
        let (item, at) = (self.c.item.clone(), row.id());
        if let Err(e) = self.set_item_row(&row) {
            println!("item-row: Task: {id} is a closed row, not recorded ({e}): agent-queue set {item} row={at}");
            return Ok(());
        }
        self.item_again()?;
        self.set_row();
        println!("item-row: recorded {at} from the body's Task: line, a row already closed");
        Ok(())
    }

    pub(super) fn set_item_row(&self, row: &Row) -> Result<(), String> {
        let (at, words) = (format!("row={}", row.id()), lane_words(row));
        let mut args = vec!["set", self.c.item.as_str(), &at];
        args.extend(words.iter().map(String::as_str));
        self.c.aq_do(&args)
    }

    /// The post-merge half of link_task_row's returned case. The row is un-started unless another open item works it
    /// now, and gets the part_note detail once, so dispatch takes it again for the rest of its goal and keeps its id.
    pub(super) fn reopen_part_row(&self) {
        let Some(PartRow { row, back, noted }) = &self.part_row else {
            return;
        };
        let (sheet, id, note) = (row.sheet(), row.key.as_str(), self.part_note());
        let by_hand = sheet.join(" ");
        match self.c.row_worker(&row.id()) {
            None => println!("board: agent-queue owner-check failed, so \"{id}\" is not known free of another open item; reopen by hand: notes {by_hand} unstart {id}"),
            Some(other) if !other.is_empty() => println!("board: \"{id}\" left as is, {other} works it now"),
            Some(_) => match notes(&[&sheet[..], &["unstart", id]].concat()) {
                (0, _) => println!("board: \"{id}\" back to open, its item {back} was returned unfinished"),
                (_, out) => println!("board: \"{id}\" not un-started ({}); by hand: notes {by_hand} unstart {id}", lastline(&out)),
            },
        }
        if *noted {
            return println!("board: \"{id}\" already notes #{}", self.c.pr);
        }
        match notes(&[&sheet[..], &["edit", id, "--detail", &note]].concat()) {
            (0, _) => println!("board: \"{id}\" noted \"{note}\""),
            (_, out) => println!("board: \"{id}\" not noted ({}); by hand: notes {by_hand} edit {id} --detail \"{note}\"", lastline(&out)),
        }
    }

    /// An item with no row (none recorded, linked or taken) gets one for the PR it landed, so the version roll and `hub
    /// releases check` name the PR: unity-core-playground #3792, #3795 and #3804 were named by no row (ar-10649). It is
    /// added on its project's agent board from the item's title, typed by `ptask propose`, under the vouched `--origin
    /// agent-land` that admission row notes-admit-landed lets past the outbox, and recorded as the item's row; the board
    /// step closes it with the PR as proof. Left out: an item whose row waits in the outbox (`intake:`, which
    /// inbox-triage files and links), and the work with a record of its own that add files no row for (queue/addrun.rs
    /// story): a job, a board: or ask: item, a canary or a trainee. A twin (add exits 3) is not adopted: it is a word
    /// match, and closing it with this PR would close an open row for other work.
    // gate: none
    pub(super) fn landed_row(&mut self) -> Gate {
        if self.row.is_some() || self.apart() {
            return Ok(());
        }
        let Some(mut row) = self.agent_board() else {
            return Ok(());
        };
        let (item, pr) = (self.c.item.clone(), self.c.pr.clone());
        let text = match self.row_text(&row) {
            Ok(t) => t,
            Err(why) => {
                println!("item-row: {why}, so #{pr} gets no row");
                return Ok(());
            }
        };
        let sheet = row.sheet().join(" ");
        let full = format!(
            "{text} {}",
            row_tags(&self.c.of("priority"), &self.c.of("tags"))
        );
        let detail = format!("item: {item}");
        let (rc, out) = row.notes(&[
            "add",
            "--origin",
            "agent-land",
            "--detail",
            &detail,
            "--",
            &full,
        ]);
        let id = marker_id(&out);
        let board = &row.board;
        match (rc, id) {
            (4, _) => println!("item-row: the row for #{pr} went to the outbox (--origin agent-land not vouched), so inbox-triage files it open: close it then with --proof pr:{}", self.c.pr_ref),
            (3, _) => println!("item-row: the row for #{pr} twins open row {board}:{}, so nothing was added: if that row is this work, agent-queue set {item} row={board}:{}, then re-run agent-land {pr} --item {item}", id.unwrap_or("?"), id.unwrap_or("<id>")),
            (0, Some(id)) => {
                row.key = id.to_string();
                if let Err(e) = self.set_item_row(&row) {
                    println!("item-row: {at} added for #{pr}, not recorded ({e}): agent-queue set {item} row={at}; notes {} done {id} --proof pr:{}", sheet, self.c.pr_ref, at = row.id());
                    return Ok(());
                }
                self.item_again()?;
                self.set_row();
                println!("item-row: added {} for #{pr}, an item with no row", row.id());
            }
            _ => println!("item-row: no row added for #{pr} ({}); by hand: notes {} add -- \"{full}\", then agent-queue set {item} row={board}:<id>", lastline(&out), sheet),
        }
        Ok(())
    }

    /// A row to be on the agent board of the item's project; none for a project with no board, which has no row for a
    /// release to read.
    fn agent_board(&self) -> Option<Row> {
        let reg = super::place::registry()?;
        let board = reg.board(&self.c.of("project"))?;
        let lab = reg.tracker(&board).and_then(|t| t.get("lab"));
        Some(Row {
            prof: lab.and_then(|v| v.as_str()).unwrap_or("").to_string(),
            board,
            lane: "agent".into(),
            ..Row::default()
        })
    }

    /// The item's work has a record of its own (landed_row's Left out).
    fn apart(&self) -> bool {
        let of = |k: &str| self.c.of(k);
        let from = of("from");
        of("mode") == "job"
            || ["board:", "ask:"].iter().any(|p| from.starts_with(p))
            || ["canary", "trainee"].contains(&from.as_str())
            || !of("takes").is_empty()
            || !of("intake").is_empty()
    }

    /// The words of a new row for the item, as `ptask propose` types its title, else its task's first line; or why not.
    fn row_text(&self, row: &Row) -> Result<String, String> {
        let item = &self.c.item;
        let (title, task) = (self.c.of("title"), self.c.of("task"));
        let text = Some(title.as_str())
            .filter(|t| !t.is_empty())
            .or_else(|| task.lines().find(|l| !l.trim().is_empty()))
            .ok_or_else(|| format!("{item} has no title or task to name a row by"))?;
        match row.notes(&["propose", "--", text]) {
            (0, t) if t.is_empty() => Err(format!("notes proposed an empty title for {item}")),
            (0, t) => Ok(t),
            (_, e) => Err(format!("no row proposed for {item} ({})", lastline(&e))),
        }
    }

    /// The item's row where the board has it now: a row a triage moved since keeps its id, and closes there.
    pub(super) fn locate_row(&mut self) {
        let Some(row) = self.row.as_mut().filter(|r| is_row_id(&r.key)) else {
            return;
        };
        let feed = board(&[]).unwrap_or(Value::Null);
        let live =
            |r: &Value| r.str_at("id") == row.key && ["open", "doing"].contains(&r.str_at("state"));
        let Some(hit) = one(&feed, live).map(Row::of) else {
            return;
        };
        let known = !hit.board.is_empty() && ["agent", "human"].contains(&hit.lane.as_str());
        let same = hit.board == row.board
            && hit.lane == row.lane
            && (row.prof.is_empty() || hit.prof == row.prof);
        if known && !same {
            let moved = format!(
                "{}, {} lane{}",
                row.board,
                row.lane,
                opt(", profile ", &row.prof)
            );
            *row = Row { moved, ..hit };
        }
    }

    /// The id of each row the item takes (its `takes:`), its own left out: the rows its landing closes beside it. The
    /// one source of them for a oneshot's --takes and a plan phase's `takes <row-id>`, which add --plan copies there.
    pub(super) fn taken_rows(&self) -> Vec<String> {
        let (own, takes) = (self.c.of("row"), self.c.of("takes"));
        let ids = takes
            .split_whitespace()
            .map(row_id)
            .filter(|id| *id != row_id(&own));
        ids.map(str::to_string).collect()
    }

    /// Each row still open on a board closes with this PR as proof, as the item's own row does, unless another open item
    /// works it. `agent-queue close-merged` is the one close on a merge (queue/closerows.rs): it says a line a row.
    pub(super) fn close_rows(&self, ids: &[String]) {
        if ids.is_empty() {
            return;
        }
        let mut args = vec!["close-merged"];
        if !self.c.item.is_empty() {
            args.extend(["--slug", &self.c.item]);
        }
        args.extend(["--pr", self.pr_name()]);
        if !self.oid.is_empty() {
            args.extend(["--commit", &self.oid]);
        }
        args.extend(ids.iter().map(String::as_str));
        let r = self.c.aq(&args);
        print!("{}", r.out);
        eprint!("{}", r.err);
        if let Some(line) = close_failed(r.rc, ids) {
            println!("{line}");
        }
    }

    /// Once --plan has no open phase left, each row on its `rows:` line closes.
    pub(super) fn close_plan_rows(&self) {
        if self.c.partial {
            return;
        }
        let left = |why: &str| {
            let rows = plans::read(&self.c.plan).map_or(Vec::new(), |t| plans::rows(&t));
            println!("rows: left open, the plan {why}: {}", rows.join(" "));
        };
        match plans::rows_due(&self.c.plan) {
            Ok(ids) => self.close_rows(&ids),
            Err(2) => left("is superseded"),
            Err(3) => left("deferred a phase"),
            Err(_) => {}
        }
    }

    /// An item that names no plan, landed with no --plan, ticks the one approved plan its board row has when that plan
    /// has exactly one open phase: a hand session's plan, whose item no chain carries, read overdue and then orphaned
    /// (ar-7074, plans_unqueued).
    pub(super) fn hand_plan(&mut self) {
        let c = &self.c;
        if !c.plan.is_empty()
            || !c.phase.is_empty()
            || c.partial
            || self.failing()
            || !c.of("plan").is_empty()
        {
            return;
        }
        let row = c.of("row");
        let key = row.split_once(':').map_or("", |(_, k)| k);
        let Some(plan) = plan_for_row(&c.plan_store, key, &c.item, &crate::var("HOME")) else {
            return;
        };
        let open: Vec<String> = open_phases(&plan)
            .into_iter()
            .filter(|p| !p.is_empty())
            .collect();
        let [phase] = &open[..] else { return };
        let whose = if key.is_empty() { &c.item } else { key };
        println!("plan: no plan named, {plan} is the approved plan for {whose}; its one open phase is ticked");
        (self.c.plan, self.c.phase) = (plan, phase.clone());
    }

    /// Each plan phase this landing finishes, as (plan, N), whether or not the call names it: the item's `plan:` and
    /// `phases:`, else the phases its task names, and each phase its row or a row it takes names in that row's brief (a
    /// "close out ar-N" item of one plan runs another plan's phase through the row). Read before the merge, while the
    /// rows are open. Why: a phase item filed with no plan:, or run from its row, merged with its box open, as the tick
    /// waited on a --plan the session had to pass by hand, while plan_landed read it landed (2026-12-17, ar-10389).
    pub(super) fn landed_phases(&mut self) {
        if self.c.partial || self.failing() {
            return;
        }
        let of = |k: &str| self.c.of(k);
        let (plan, phases, row, takes) = (of("plan"), of("phases"), of("row"), of("takes"));
        let own = row.split_once(':').map_or("", |(_, k)| k);
        let mut ids: Vec<&str> = takes
            .split_whitespace()
            .map(row_id)
            .chain([own])
            .filter(|id| is_row_id(id))
            .collect();
        ids.sort_unstable();
        ids.dedup();
        let mut named = if plan.is_empty() || phases.is_empty() {
            task_plan_phases(&of("task"))
        } else {
            vec![(plan, phases)]
        };
        if !ids.is_empty() {
            let args: Vec<&str> = ids.iter().flat_map(|id| ["--id", id]).collect();
            for r in board(&args).unwrap_or(Value::Null).at("rows").items() {
                let d = r.at("details");
                let brief = d.as_str().map_or_else(
                    || {
                        d.items()
                            .iter()
                            .map(Value::text)
                            .collect::<Vec<_>>()
                            .join("\n")
                    },
                    str::to_string,
                );
                named.extend(task_plan_phases(&brief));
            }
        }
        self.land_phases.clear();
        for (plan, phases) in named {
            let plan = realpath_m(&expand_home(&plan));
            // A pointer stub is one phase of its canonical plan, whatever number named the stub.
            let (plan, phases) = plans::pointer(&plan, &crate::var("HOME"))
                .map_or((plan, phases), |(p, n)| (p, n.to_string()));
            for n in phases.split([',', ' ']).filter(|n| !n.is_empty()) {
                let one = (plan.clone(), n.to_string());
                if !self.land_phases.contains(&one) {
                    self.land_phases.push(one);
                }
            }
        }
    }

    pub(super) fn failing(&self) -> bool {
        self.c.verdict == "fail"
    }
}

/// The boards' done feed lists row ID on BOARD as done, not dropped, so a done that matched no open row met one already
/// ticked (by hand, or by another landing), not a missing or dropped row (ar-4189).
pub(super) fn row_closed(row: &Row) -> bool {
    let feed = board(&["--done-days", DONE_DAYS]).unwrap_or(Value::Null);
    let hit = |r: &Value| {
        let gone = r
            .str_at("marker")
            .split(' ')
            .any(|w| w.starts_with("dropped:") || w.starts_with("dup:"));
        r.str_at("project") == row.board && r.str_at("id") == row.key && !gone
    };
    feed.at("done").items().iter().any(hit)
}

/// The priority and size tags of a landed item's row.
fn row_tags(priority: &str, tags: &str) -> String {
    let prio = if ["urgent", "high", "normal", "low"].contains(&priority) {
        priority
    } else {
        "normal"
    };
    let size = tags.match_indices("#size/").find_map(|(i, m)| {
        let rest = &tags[i + m.len()..];
        let end = rest
            .find(|c: char| !c.is_ascii_lowercase())
            .unwrap_or(rest.len());
        (end > 0).then(|| &rest[..end])
    });
    format!("#{prio} #size/{}", size.unwrap_or("s"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_marker_gives_the_rows_id() {
        assert_eq!(
            marker_id("added\n- [ ] x #high <!-- filed:2026 id:ar-12 by:x -->"),
            Some("ar-12")
        );
        assert_eq!(marker_id("- [ ] x <!--id:ar-9-->\n"), Some("ar-9-->"));
        assert_eq!(marker_id("id:ar-1 with no marker"), None);
    }

    #[test]
    fn a_row_id_ends_in_a_number() {
        assert!(is_row_id("ar-12") && is_row_id("a_b-c-3"));
        assert!(!is_row_id("ar-x") && !is_row_id("12-3") && !is_row_id("ship"));
    }

    #[test]
    fn a_landed_rows_tags_have_their_defaults() {
        assert_eq!(row_tags("high", "#a #size/m"), "#high #size/m");
        assert_eq!(row_tags("odd", "#size/9"), "#normal #size/s");
    }

    #[test]
    fn a_row_names_its_sheet() {
        let r = Row {
            prof: "p".into(),
            board: "b".into(),
            lane: "agent".into(),
            key: "b-1".into(),
            moved: String::new(),
        };
        assert_eq!(r.sheet().join(" "), "--profile p ptask b --owner agent");
        assert_eq!(
            Row {
                lane: "human".into(),
                prof: String::new(),
                ..r
            }
            .sheet()
            .join(" "),
            "ptask b"
        );
    }

    #[test]
    fn the_rows_plan_is_the_one_open_one() {
        let store = std::env::temp_dir().join(format!("plan-for-row-{}", std::process::id()));
        let live = store.join("_live");
        std::fs::create_dir_all(&live).unwrap();
        let put = |n: &str, t: &str| std::fs::write(live.join(n), t).unwrap();
        put("titled.md", "# AR-7: do it\n## Phases\n- [ ] one\n");
        put("other.md", "# ar-70: no\n## Phases\n- [ ] one\n");
        std::fs::write(
            store.join("approved.jsonl"),
            "{\"plan\":\"/x/titled.md\"}\n{\"plan\":\"/x/other.md\"}\n",
        )
        .unwrap();
        let s = store.display().to_string();
        let got = |id: &str, item: &str| {
            plan_for_row(&s, id, item, "/h").map(|p| p.rsplit('/').next().unwrap().to_string())
        };
        assert_eq!(got("ar-7", "x"), Some("titled.md".into()));
        assert_eq!(got("ar-8", "other"), Some("other.md".into()));
        assert_eq!(got("ar-7", "other"), None); // two
        put("titled.md", "# AR-7: do it\n## Phases\n- [x] one\n");
        assert_eq!(got("ar-7", "x"), None);
        std::fs::remove_dir_all(&store).unwrap();
    }
}
