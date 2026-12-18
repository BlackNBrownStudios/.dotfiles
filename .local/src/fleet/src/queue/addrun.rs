//! `agent-queue store add-run`: one add, its steps in order, in one process: resolve, the row type,
//! admit, the hold (under the queue lock), takes, the story row, shape_sig, the write (under the lock
//! again, with its item_event) and mark_row. lib/add.sh's cmd_add parses the call and knows the caller
//! (caller.sh: in a session, pulled, landing, at hand), then calls this op once; it starts the item at
//! add and settles an overlap with what the op hands back on `--record-fd`.
//!
//! The lock is let go while notes writes the story row, which can be slow: held, a slow notes stalled
//! every queue reader (ar-5606). Back under the lock, the slug and its owners are checked again, since
//! another add may have come in meanwhile; a row this add filed stays for dispatch to promote.
//!
//! Exit: 0 written (`<state> <slug> -> <file>` on stdout); 1 a refusal as die said it (`agent-queue:
//! <why>` on stderr); AQ_EX_FINISHED, admit::EX_HELD, admit::EX_GATED and addcheck::EX_OWNED an add the
//! queue does not take; EX_TEMPFAIL a lock that stayed busy; 64 a call or a step's refusal.

use super::addcheck::{self, Checks};
use super::additem::{self, Item};
use super::addops::{self, map, map_file, sh, stdin_text};
use super::addsteps::{self, Admit, Resolve, Resolved};
use super::admitops::{self, v};
use super::cli::{hold_world, read_shared, take_exclusive, EX_NO};
use super::hold::World;
use super::itemevent::{self, Event};
use super::storyfile::{self, Filing};
use super::storyops::{file_with, row_owner, Unread};
use super::storyprio::{self, Names};
use super::takes::{self, Refusal};
use super::{admission, admit, hold, owners, store, story, tags, writers};
use crate::call::Call;
use crate::clock;
use agent_core::admission::Table;
use project_map::Registry;
use std::fs::File;
use std::io::Write;
use std::os::fd::FromRawFd;
use std::path::Path;

/// AQ_EX_FINISHED: the slug's work already finished ok.
const EX_FINISHED: i32 = 4; // mechanism: the exit contract agent-queue add's callers read

/// The op's flags: the add's values after cmd_add's parse, the caller's identity, the settings the
/// bash entry holds; with the hold world besides.
pub const FLAGS: [&str; 44] = [
    "--map",
    "--project",
    "--mode",
    "--priority",
    "--priority-given",
    "--tags",
    "--after",
    "--from",
    "--from-given",
    "--agent",
    "--slug",
    "--running",
    "--session",
    "--window",
    "--host",
    "--title",
    "--epic",
    "--want",
    "--row",
    "--takes",
    "--pr",
    "--run",
    "--weight",
    "--repeat",
    "--in-session",
    "--land",
    "--pull",
    "--pull-ok",
    "--caller-item",
    "--me",
    "--plan",
    "--phases",
    "--phase-keys",
    "--item-takes",
    "--why",
    "--rows-filed",
    "--keep-after",
    "--own-pr-set",
    "--held-days",
    "--admission-log",
    "--sid",
    "--aq-by",
    "--wake-lib",
    "--record-fd",
];

/// How a step ends the add: with an exit it has said, or a failure the op reports (exit 64).
enum End {
    Exit(i32),
    Fail(String),
}

impl From<String> for End {
    fn from(e: String) -> Self {
        End::Fail(e)
    }
}

/// A step's result: Err ends the add.
type Step<T> = Result<T, End>;

fn exit<T>(rc: i32) -> Step<T> {
    Err(End::Exit(rc))
}

/// A refusal as die said it.
fn die<T>(why: &str) -> Step<T> {
    eprintln!("agent-queue: {why}");
    exit(EX_NO)
}

fn on(c: &Call, k: &str) -> bool {
    !v(c, k).is_empty()
}

fn first_line(s: &str) -> &str {
    s.split('\n').next().unwrap_or("")
}

/// An owner check's line on stderr; its exit ends the add unless 0.
fn said(s: &addcheck::Said) -> Step<()> {
    if let Some(l) = &s.err {
        eprintln!("{l}");
    }
    match s.rc {
        0 => Ok(()),
        rc => exit(rc),
    }
}

/// owner_check over items read under the lock this process holds.
fn owners_held(dir: &Path, q: &Checks) -> Step<()> {
    let steps = q.steps();
    if steps.is_empty() {
        return Ok(());
    }
    said(&addcheck::check(&owners::active_items(dir), q, &steps)?)
}

/// owner_check with no lock held: the items read under the shared lock.
fn owners_shared(c: &Call, dir: &Path, q: &Checks) -> Step<()> {
    let steps = q.steps();
    if steps.is_empty() {
        return Ok(());
    }
    match read_shared(c, dir, || owners::active_items(dir))? {
        Ok(items) => said(&addcheck::check(&items, q, &steps)?),
        Err(busy) => {
            said(&addcheck::unread(q, &steps)).ok();
            exit(busy)
        }
    }
}

/// add_row_type: the conventional-commit type, area and title of the add's first line (`notes row
/// parse`), all empty but the title when it does not parse.
fn row_type(n: &dyn story::Notes, line: &str, slug: &str) -> (String, String, String) {
    let (rc, out) = n.call(
        "",
        &["row", "parse"],
        &story::Extra {
            stdin: Some(line),
            ..Default::default()
        },
    );
    if rc != 0 || out.is_empty() {
        eprintln!("agent-queue: notes row parse failed, so {slug} is untyped (an old notes? notes-bootstrap --build-only)");
        return (String::new(), String::new(), line.to_string());
    }
    let f: Vec<&str> = first_line(&out).split('\t').collect();
    let at = |i: usize| f.get(i).copied().unwrap_or("").to_string();
    if at(3) == "1" {
        (at(0), at(1), at(2))
    } else {
        (String::new(), String::new(), line.to_string())
    }
}

/// The add as it goes through its steps.
struct Add<'a> {
    c: &'a Call,
    dir: &'a Path,
    reg: Option<Registry>,
    n: &'a dyn story::Notes,
    text: String,
    r: Resolved,
    ctype: String,
    carea: String,
    ctitle: String,
    from: String,
    after: String,
    under_way: bool,
    rows: String,
    gates: String,
    priority: String,
    priority_given: bool,
    takes: String,
    story: String,
    sboard: String,
    sprof: String,
    srow: String,
    overlap: String,
    intake: String,
}

impl Add<'_> {
    fn f(&self, k: &str) -> &str {
        v(self.c, k)
    }

    fn running(&self) -> bool {
        on(self.c, "--running")
    }

    fn state(&self) -> &'static str {
        if self.running() {
            "running"
        } else {
            "queued"
        }
    }

    /// Only a session taking the item works it. One queueing it for later did not, and outcomes
    /// would charge that session's cost and revert count to this item.
    fn sid(&self) -> &str {
        if self.running() {
            self.f("--sid")
        } else {
            ""
        }
    }

    fn has_story(&self) -> bool {
        !self.story.is_empty()
    }

    /// The title the add's row and log lines read: its --title, else its task's first line.
    fn hold_title(&self) -> &str {
        match self.f("--title") {
            "" => first_line(&self.text),
            t => t,
        }
    }

    fn lock(&self) -> Step<File> {
        take_exclusive(self.c, self.dir)?.map_err(End::Exit)
    }

    fn checks(&self) -> Checks<'_> {
        Checks {
            slug: &self.r.slug,
            me: self.f("--me"),
            own_plan: self.f("--plan"),
            tags: self.f("--tags"),
            from: &self.from,
            pr: self.f("--pr"),
            line: first_line(&self.text),
            ..Default::default()
        }
    }

    fn log(&self, why: &str) -> Result<(), String> {
        admitops::admission_log(
            self.f("--held-days"),
            Path::new(self.f("--admission-log")),
            [
                &self.from,
                &self.r.project,
                &self.r.slug,
                self.hold_title(),
                why,
            ],
        )
        .map(drop)
    }

    fn filing<'b>(&'b self, title: &'b str, want: &'b str) -> Filing<'b> {
        Filing {
            project: &self.r.project,
            title,
            priority: &self.priority,
            epic: self.f("--epic"),
            want,
            body: &self.text,
            tags: self.f("--tags"),
            plan: self.f("--plan"),
            takes: self.f("--item-takes"),
            why: self.f("--why"),
            repeat: on(self.c, "--repeat"),
            in_session: on(self.c, "--in-session"),
            ..Default::default()
        }
    }

    /// add_hold: under the lock, the add refused when its slug is queued, its work owned or finished,
    /// or its after: unknown; one the queue does not take files its board row instead (add_board_hold).
    /// The time it was added.
    fn hold(&self, land_pull: &dyn Fn() -> bool) -> Step<String> {
        let lock = self.lock()?;
        let copies = store::active_copies(self.dir, &self.r.slug);
        if copies.len() > 1 {
            return die(&super::cli::twins(&self.r.slug, &copies));
        }
        if !copies.is_empty() {
            return die(&format!("already in the queue: {}", self.r.slug));
        }
        owners_held(self.dir, &self.checks())?;
        // Checked before slug is reused below: an explicit --slug is the same work by name.
        if !on(self.c, "--repeat") {
            let text = if self.r.slug_from_text {
                self.text.as_str()
            } else {
                ""
            };
            if let Some(why) =
                addcheck::finished(self.dir, &self.r.slug, text, &self.from, addops::reopened)
            {
                eprintln!("agent-queue: {why}");
                return exit(EX_FINISHED);
            }
        }
        if !self.rows.is_empty() || !(on(self.c, "--pull-ok") || (self.under_way && land_pull())) {
            let rc = self.board_hold(lock)?;
            return exit(rc);
        }
        if let Err(e) = writers::check_after(self.dir, &self.after, &self.r.slug) {
            return die(&e);
        }
        if self.running() && !self.carea.is_empty() {
            let q = Checks {
                me: self.f("--me"),
                own_plan: self.f("--plan"),
                project: &self.r.project,
                area: &self.carea,
                ..Default::default()
            };
            owners_held(self.dir, &q)?;
        }
        drop(lock);
        Ok(clock::utc_z(clock::now()))
    }

    /// add_board_hold: an add that is not the queue's to pull, or that waits on a board row, is logged
    /// and left on the board: its row gated or kept, or a new row filed for it (overflow_row). The exit.
    fn board_hold(&self, lock: File) -> Step<i32> {
        let gates = self.gates.as_str();
        self.log(if gates.is_empty() {
            "board-only"
        } else {
            "gated"
        })?;
        drop(lock);
        let row = self.f("--row");
        let (rboard, rlab) = match (&self.reg, !row.is_empty() && !gates.is_empty()) {
            (Some(r), true) => {
                let (b, l, _) = story::project_board(r, &self.r.project);
                (b, l)
            }
            _ => Default::default(),
        };
        let tags: Vec<String> = gates.split_whitespace().map(String::from).collect();
        let gate = || {
            let at = format!("{rboard}:{row}");
            let (hint, ok) = self.n.gate(&at, &rlab, "agent", &tags);
            if ok {
                Ok(at)
            } else {
                Err(hint)
            }
        };
        let s = match admit::board_hold(row, &self.from, &self.r.slug, gates, gate) {
            Ok(s) => s,
            Err(e) => return die(&e),
        };
        let rc = admitops::say(&s);
        if rc > 1 {
            return Ok(rc);
        }
        let kept = self.keep()?;
        let rc = admitops::say(&admit::overflow_said(
            &kept,
            &self.r.project,
            &self.r.slug,
            gates,
        ));
        Ok(if rc == 0 { admit::EX_HELD } else { rc })
    }

    /// overflow_row: the add's row kept on the board, gated by its gates; its lines as file_story said them.
    fn keep(&self) -> Step<String> {
        let want = match self.f("--want") {
            "" if tags::requested(self.f("--tags")) => "human",
            w => w,
        };
        let Some(reg) = &self.reg else {
            return Ok(String::new());
        };
        let f = Filing {
            keep: "keep",
            gates: &self.gates,
            ..self.filing(self.hold_title(), want)
        };
        match file_with(self.c, self.dir, reg, self.n, &f) {
            Ok(said) => {
                said.err.iter().for_each(|l| eprintln!("{l}"));
                Ok(said.out.join("\n"))
            }
            Err(e) => die(&e),
        }
    }

    /// add_takes: the rows the add takes, each refused when another live item works it.
    fn takes(&mut self) -> Step<()> {
        let (dir, plan) = (self.dir, self.f("--plan"));
        // A busy lock reads as no owner, as live_owner's `$(...)` read it; any other failure stops the add.
        let owner = |row: &str| match row_owner(self.c, dir, plan, row) {
            Ok(o) => Ok(o),
            Err(Unread::Busy) => Ok(None),
            Err(Unread::Stop(e)) => Err(e),
        };
        match takes::add_takes(self.n, &owner, self.f("--takes"), self.f("--item-takes")) {
            Ok((rows, warned)) => {
                warned.iter().for_each(|l| eprintln!("{l}"));
                self.takes = rows.join(" ");
                Ok(())
            }
            Err(Refusal::Die(e)) => die(&e),
            Err(Refusal::Stop(e)) => Err(e.into()),
        }
    }

    /// link_row: the open row `id` on `project`'s board, started; Err the refusal, said as die said it.
    fn link(&self, id: &str, project: &str) -> Result<Result<String, String>, String> {
        let Some(reg) = &self.reg else {
            return Ok(Err(format!(
                "agent-queue: --row {id}: {project} has no agent board (no lab or code in {}, nor a board key naming one)",
                self.f("--map")
            )));
        };
        let stop = std::cell::RefCell::new(None);
        let owner = |row: &str| {
            row_owner(self.c, self.dir, self.f("--plan"), row).map_err(|u| {
                if let Unread::Stop(e) = u {
                    *stop.borrow_mut() = Some(e);
                }
            })
        };
        let linked = storyfile::link_row(self.n, reg, self.f("--map"), &owner, id, project);
        if let Some(e) = stop.into_inner() {
            return Err(e);
        }
        Ok(linked.map_err(|why| format!("agent-queue: {why}")))
    }

    /// story_owed: the add is owed its story row past the board's daily intake cap.
    fn story_owed(&self) -> bool {
        self.running()
            || self.under_way
            || on(self.c, "--land")
            || matches!(self.from.as_str(), "auto:validate" | "auto:adopt")
    }

    /// add_story: the board row the add works, linked or filed. None for work with its own record: a
    /// canary, a trainee review (the trainee's row), an ask's resume (ask-resume sets its row), a job
    /// item (its command is its record: a row would let a failed job un-start it).
    fn story(&mut self) -> Step<()> {
        let own_record = self.f("--mode") == "job"
            || self.from.starts_with("board:")
            || self.from.starts_with("ask:")
            || matches!(self.from.as_str(), "canary" | "trainee");
        let (story, linked_row) = if own_record {
            (String::new(), false)
        } else if !self.f("--row").is_empty() {
            (self.story_given()?, true)
        } else {
            self.story_found()?
        };
        let mut kept = Vec::new();
        for l in story.split('\n').filter(|l| !l.is_empty()) {
            match l.strip_prefix("overlaps\t") {
                Some(o) => self.overlap = o.to_string(),
                // file_story: the row went to the outbox, so intake decides it.
                None if l == "intake" => self.intake = "1".into(),
                None => kept.push(l),
            }
        }
        self.story = kept.join("\n");
        if let Some(msg) = admit::story_refused(&self.story, &self.r.slug) {
            eprintln!("{msg}");
            return exit(admit::EX_GATED);
        }
        if self.has_story() {
            let mut f = first_line(&self.story).split('\t');
            let mut next = || f.next().unwrap_or("").to_string();
            (self.sboard, self.sprof, self.srow) = (next(), next(), next());
        }
        self.story_linked(linked_row)
    }

    /// The --row the add names, linked. A row moved to another sheet keeps its id, so its code can
    /// name the sheet it left; the sheet the caller named is the other one it can be open on (apo-108
    /// on dodginballs, 2026-11-10). Neither: the code sheet's refusal.
    fn story_given(&mut self) -> Step<String> {
        let row = self.f("--row");
        let why = match self.link(row, &self.r.project)? {
            Ok(t) => return Ok(t),
            Err(why) => why,
        };
        if self.r.project != self.r.resolved {
            if let Ok(t) = self.link(row, &self.r.resolved)? {
                self.r.project = self.r.resolved.clone();
                return Ok(t);
            }
        }
        eprintln!("{why}");
        exit(EX_NO)
    }

    /// With no --row: the item's prior row, else the row its title names, else a row filed for it;
    /// whether it was linked.
    fn story_found(&mut self) -> Step<(String, bool)> {
        if let Some(reg) = &self.reg {
            let prior =
                storyfile::prior_story(self.n, reg, self.dir, &self.r.slug, &self.r.project)
                    .unwrap_or_default();
            if !prior.is_empty() {
                return Ok((prior, false));
            }
        }
        if !self.r.named.is_empty() {
            if let Ok(t) = self.link(&self.r.named, &self.r.named_project)? {
                self.r.project = self.r.named_project.clone();
                eprintln!(
                    "agent-queue: {} works row {}, which its title names; it closes that row when it lands",
                    self.r.slug, self.r.named
                );
                return Ok((t, true));
            }
        }
        let mut story = String::new();
        if let Some(reg) = &self.reg {
            let f = Filing {
                item: &self.r.slug,
                owed: self.story_owed(),
                overlap_out: true,
                ..self.filing(self.hold_title(), self.f("--want"))
            };
            let said = match file_with(self.c, self.dir, reg, self.n, &f) {
                Ok(s) => s,
                Err(e) => return die(&e),
            };
            said.err.iter().for_each(|l| eprintln!("{l}"));
            story = said.out.join("\n");
        }
        self.priority_given = false;
        Ok((story, false))
    }

    /// The linked row's checks: another live item's row refused, the brief taken, its priority read.
    fn story_linked(&mut self, linked_row: bool) -> Step<()> {
        if !linked_row {
            return Ok(());
        }
        // A row another live item works is refused before its brief takes this add's lines; the write
        // checks again under the lock.
        if !self.srow.is_empty() {
            let q = Checks {
                slug: &self.r.slug,
                me: self.f("--me"),
                own_plan: self.f("--plan"),
                story_board: &self.sboard,
                story_row: &self.srow,
                running: self.f("--running"),
                ..Default::default()
            };
            owners_shared(self.c, self.dir, &q)?;
        }
        let s = storyfile::brief_to_row(self.n, &self.sboard, &self.sprof, &self.srow, &self.text);
        s.out.iter().for_each(|l| println!("{l}"));
        s.err.iter().for_each(|l| eprintln!("{l}"));
        // A --running add that named no priority records its row's (ar-4374: a default high made 167 of
        // 641 high done items, 11-19..21, session records of normal rows).
        if self.running() && !self.priority_given {
            self.priority =
                storyprio::board_row_priority(self.n, &self.sboard, &self.srow, &self.priority);
        }
        Ok(())
    }

    /// add_shape_sig: a shaping row's promote records how the row read, so a reshape is seen.
    fn shape_sig(&self) -> String {
        let Some(rest) = self.from.strip_prefix("board:") else {
            return String::new();
        };
        match (
            hold::has_word(self.f("--tags"), "shaping"),
            rest.rsplit_once(':'),
        ) {
            (true, Some((p, k))) => takes::shape_sig(self.n, p, k).unwrap_or_default(),
            _ => String::new(),
        }
    }

    /// add_overlap: an add whose row reads like one a live item works is told so.
    fn overlap_said(&self) {
        let (s, o) = (&self.r.slug, &self.overlap);
        if o.is_empty() {
            return;
        }
        if self.running() {
            eprintln!("agent-queue: {s} overlaps {o}, which already works a row like this one: agent-queue show {o}; check its work before you build the same thing");
        } else {
            eprintln!("agent-queue: {s} overlaps {o}, which already works a row like this one; dispatch skips it while {o} is running, waiting or in review, unless it is urgent or red; agent-queue set {s} overlaps= clears it");
        }
    }

    /// add_write: back under the lock, the item written with its event, its row marked. Its file.
    fn write(&self, now: &str, shape_sig: &str) -> Step<String> {
        let lock = self.lock()?;
        if !store::active_copies(self.dir, &self.r.slug).is_empty() {
            let open = if self.has_story() {
                format!("; row {} on {} stays open", self.srow, self.sboard)
            } else {
                String::new()
            };
            return die(&format!(
                "already in the queue: {} (added while its row was written{open})",
                self.r.slug
            ));
        }
        let q = Checks {
            story_board: &self.sboard,
            story_row: &self.srow,
            running: self.f("--running"),
            ..self.checks()
        };
        owners_held(self.dir, &q)?;
        let stamp = clock::local_stamp(clock::now());
        let text = self.item_text(now, shape_sig);
        let path = match additem::write(self.dir, self.state(), &self.r.slug, &stamp, &text) {
            Ok(p) => p.display().to_string(),
            Err(why) => return die(&why),
        };
        self.recorded(&path)?;
        // The rest writes the board (notes) or starts the item, which takes the lock itself.
        drop(lock);
        self.written(&path);
        Ok(path)
    }

    /// The item's file as additem writes it.
    fn item_text(&self, now: &str, shape_sig: &str) -> String {
        let sid = self.sid();
        let account = addops::account("", sid);
        let row = if self.has_story() {
            format!("{}:{}", self.sboard, self.srow)
        } else {
            String::new()
        };
        let f = |k| self.f(k);
        Item {
            slug: &self.r.slug,
            project: &self.r.project,
            mode: f("--mode"),
            priority: &self.priority,
            weight: &self.r.weight,
            run: f("--run"),
            title: f("--title"),
            ctype: &self.ctype,
            area: &self.carea,
            tags: f("--tags"),
            after: &self.after,
            overlaps: &self.overlap,
            intake: &self.intake,
            pr: f("--pr"),
            plan: f("--plan"),
            phases: f("--phases"),
            phase_keys: f("--phase-keys"),
            from: &self.from,
            agent: f("--agent"),
            now,
            running: f("--running"),
            session: f("--session"),
            window: f("--window"),
            host: f("--host"),
            sid,
            account: &account,
            row: &row,
            profile: &self.sprof,
            takes: &self.takes,
            shape_sig,
            text: &self.text,
        }
        .text()
    }

    /// Under the lock: the item's event, its admission line and the chain's promote step.
    fn recorded(&self, path: &str) -> Result<(), String> {
        itemevent::record(&Event {
            action: "item-added",
            file: path,
            to: self.state(),
            why: "",
            by: "",
            aq_by: self.f("--aq-by"),
            wake_lib: self.f("--wake-lib"),
        });
        if self.under_way {
            self.log("under-way")?;
        }
        // A --running --row record is the board's one other door to the queue besides promote
        // (row_door): the promote stage's step on the chain log, with why door=self, so the ledger
        // counts every row that reached the queue (ar-7277). Under the lock, like item_event: every chain
        // event line is written by the lock's holder (agent_queue_lock.bats, ar-5532).
        if self.running() && !self.f("--row").is_empty() {
            itemevent::chain_event(
                "promote",
                "promoted",
                &self.r.project,
                self.hold_title(),
                &[
                    ("--id", &self.srow),
                    ("--item", &self.r.slug),
                    ("--to", "running"),
                    ("--why", "door=self"),
                ],
            );
        }
        Ok(())
    }

    /// Past the lock: the write said, the board's rows marked.
    fn written(&self, path: &str) {
        println!("{} {} -> {path}", self.state(), self.r.slug);
        if self.has_story() {
            let epic = match self.f("--epic") {
                "" => String::new(),
                e => format!(", under {e}"),
            };
            println!(
                "story {} on the {} agent board{epic}",
                self.srow, self.sboard
            );
        }
        let warned = if self.running() {
            takes::mark_row(self.n, path, "run")
        } else if !self.takes.is_empty() && self.f("--item-takes").is_empty() {
            takes::mark_takes(self.n, path, "start")
        } else {
            Vec::new()
        };
        warned.iter().for_each(|l| eprintln!("{l}"));
        // A row filed before this add takes the --priority the human's own add named, since the order
        // reads the row (row_prios). A session's add leaves a linked row as it is: every session names
        // a priority (ar-2943), and its "low" would demote the human's #urgent row.
        if self.has_story() && self.priority_given && !on(self.c, "--in-session") {
            if let Some(l) = storyprio::row_prio_write(self.n, path, &self.priority) {
                eprintln!("{l}");
            }
        }
    }

    /// add_admit: what admit makes of the add (its from, after, rows and gates). A plain --running
    /// record has nothing to decide.
    fn admit(&mut self, w: &World, land_pull: &dyn Fn() -> bool) -> Result<(), String> {
        let running = self.running();
        if running && self.after.is_empty() {
            return Ok(());
        }
        let pull = on(self.c, "--pull");
        let pulled =
            !running && (!pull || !self.from.starts_with("board:")) && on(self.c, "--pull-ok");
        let got = addsteps::admit(
            w,
            &Admit {
                slug: &self.r.slug,
                running,
                after: &self.after,
                tags: self.f("--tags"),
                mode: self.f("--mode"),
                from: &self.from,
                from_given: on(self.c, "--from-given"),
                title: &self.ctitle,
                line: first_line(self.hold_title()),
                pr: self.f("--pr"),
                text: &self.text,
                caller_item: self.f("--caller-item"),
                pull,
                pulled,
                rows_filed: self.f("--rows-filed"),
                keep_after: self.f("--keep-after"),
                own_pr_set: self.f("--own-pr-set"),
            },
            land_pull,
        )?;
        (self.from, self.after, self.under_way, self.rows, self.gates) =
            (got.from, got.after, got.under_way, got.rows, got.gates);
        Ok(())
    }

    /// The steps from the hold on: the hold, takes, story, shape_sig, then the write. The item's file.
    fn steps(&mut self, land_pull: &dyn Fn() -> bool) -> Step<String> {
        let now = self.hold(land_pull)?;
        self.takes()?;
        self.story()?;
        let shape_sig = self.shape_sig();
        self.overlap_said();
        let names = Names {
            plan: self.f("--plan"),
            from: &self.from,
            title: self.f("--title"),
            text: &self.text,
            story_row: &self.srow,
            row: self.f("--row"),
            epic: self.f("--epic"),
            takes: &self.takes,
        };
        storyprio::takes_warn(self.n, &names)
            .iter()
            .for_each(|l| eprintln!("{l}"));
        self.write(&now, &shape_sig)
    }
}

impl<'a> Add<'a> {
    /// add_resolve and add_row_type: the add as cmd_add's parse gave it, its project, slug and type.
    fn new(c: &'a Call, dir: &'a Path, n: &'a dyn story::Notes) -> Result<Self, String> {
        let text = stdin_text("add-run")?;
        let (file, reg) = (map_file(c), map(c));
        let r = Resolve {
            project: v(c, "--project"),
            from: v(c, "--from"),
            row: v(c, "--row"),
            epic: v(c, "--epic"),
            want: v(c, "--want"),
            plan: v(c, "--plan"),
            title: v(c, "--title"),
            slug: v(c, "--slug"),
            weight: v(c, "--weight"),
            mode: v(c, "--mode"),
            phases: v(c, "--phases"),
            text: &text,
        };
        let r = addsteps::resolve(&file, reg.as_ref(), &r, || {
            additem::cwd_project(reg.as_ref(), &sh)
        })?;
        let line = first_line(match v(c, "--title") {
            "" => &text,
            t => t,
        });
        let (ctype, carea, ctitle) = row_type(n, line, &r.slug);
        Ok(Add {
            c,
            dir,
            reg,
            n,
            r,
            ctype,
            carea,
            ctitle,
            from: v(c, "--from").into(),
            after: v(c, "--after").into(),
            under_way: false,
            rows: String::new(),
            gates: String::new(),
            priority: v(c, "--priority").into(),
            priority_given: on(c, "--priority-given"),
            takes: String::new(),
            story: String::new(),
            sboard: String::new(),
            sprof: String::new(),
            srow: String::new(),
            overlap: String::new(),
            intake: String::new(),
            text,
        })
    }
}

/// `add-run`: the add, its steps in order; the record `<file>\x1f<slug>\x1f<priority>\x1f<from>\x1f<overlap>\x1e`
/// on `--record-fd` once it is written.
fn add_run(c: &Call, n: &dyn story::Notes) -> Step<()> {
    let out = record_fd(c)?;
    let dir = Path::new(c.need("--dir")?);
    let mut w = hold_world(c)?;
    let mut a = Add::new(c, dir, n)?;
    // add_stacks: a --plan phase or a phase brief whose plan is a file may stack on its after: item's
    // open PR; a check never does.
    w.add_stacks = a.ctype != "check"
        && (on(c, "--plan") || hold::phase_brief(&a.text).is_some_and(|p| Path::new(p).is_file()));
    w.add_project = a.r.project.clone();
    // Read at most once: admit and the hold both ask it of an under-way add.
    let pulls = std::cell::OnceCell::new();
    let land_pull = || {
        *pulls.get_or_init(|| {
            admission::pull_ok(&Table::load_or_none(), &["land-step"]).unwrap_or(false)
        })
    };
    a.admit(&w, &land_pull)?;
    let path = a.steps(&land_pull)?;
    record(out, &[&path, &a.r.slug, &a.priority, &a.from, &a.overlap])?;
    Ok(())
}

/// The descriptor `--record-fd` names, for the record the bash that starts the item reads; taken
/// first, as a close-on-exec dup with the inherited one closed, so no child (notes, a wake, a
/// background sync they start) holds the bash's `$(...)` open past this op.
fn record_fd(c: &Call) -> Result<Option<File>, String> {
    let fd: i32 = match v(c, "--record-fd") {
        "" => return Ok(None),
        n => n
            .parse()
            .map_err(|_| "--record-fd is a descriptor number")?,
    };
    // SAFETY: the bash wrapper opened fd N for this call (`N>&1` into its `$(...)`), and only this
    // takes it; closing this process's copy leaves the bash's.
    let inherited = unsafe { File::from_raw_fd(fd) };
    inherited
        .try_clone()
        .map(Some)
        .map_err(|e| format!("add-run: the record on fd {fd}: {e}"))
}

/// The record `<file>\x1f<slug>\x1f<priority>\x1f<from>\x1f<overlap>\x1e`.
fn record(out: Option<File>, fields: &[&str]) -> Result<(), String> {
    let Some(mut out) = out else {
        return Ok(());
    };
    out.write_all(format!("{}\x1e", fields.join("\x1f")).as_bytes())
        .map_err(|e| format!("add-run: the record: {e}"))
}

/// The op: it reads the hold world besides its own flags.
const OPS: [(&str, bool, &[&str]); 1] = [("add-run", true, &FLAGS)];

/// The op, on the real notes; None when the call is another op's. An add a step ended exits as it said.
pub fn op(c: &Call) -> Option<Result<i32, String>> {
    Some(
        c.owned_world(&OPS)?
            .and_then(|()| match add_run(c, &story::Real) {
                Ok(()) => Ok(0),
                Err(End::Exit(rc)) => Ok(rc),
                Err(End::Fail(e)) => Err(e),
            }),
    )
}

#[cfg(test)]
mod tests {
    /// Every flag lib/add.sh's add_run passes to add-run is one the op takes, so a rename on either
    /// side fails here and not as an exit 64 on every add.
    #[test]
    fn add_run_passes_only_flags_the_op_takes() {
        let sh = include_str!("../../../agent-queue/lib/add.sh");
        let call = sh
            .split("hold_run add-run ")
            .nth(1)
            .and_then(|r| r.split("3>&1").next())
            .expect("add_run calls add-run");
        let passed: Vec<&str> = call
            .split_whitespace()
            .filter(|w| w.starts_with("--"))
            .collect();
        assert!(passed.len() >= 40, "{passed:?}");
        for f in passed {
            assert!(
                super::FLAGS.contains(&f) || super::super::cli::HOLD_WORLD.contains(&f),
                "add_run passes {f}, add-run does not take it"
            );
        }
    }
}
