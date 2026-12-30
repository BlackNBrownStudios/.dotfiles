//! The fill (P271 of the port plan): a pass's board -> queue step. The day picks are judged
//! (`judge_once`, which asks the bash judge for the rows no verdict covers) and each promoted
//! (`fill_day`, `promote_ready`), a project class under its `min_live` is said (`floor_shortfall`),
//! and a pass whose fill held on a board behind origin is recorded (`fill-held-record`). `fill`
//! is the verb by hand (`--dry-run`, `--json`, `--wake`; `--wake` is the board-save promote).
//!
//! Its `fleet-dispatch store` ops (fill.sh's `fill_op` runs each with the pass's gates and idle
//! pools on stdin, `GATES US US POOL US`, and reads the state file back into the pass's globals):
//! judge-once --state F ...       judge the open rows no verdict covers, once a pass
//! fill-day --state F ...          promote every day pick; the pass's FILLED, FILL_HELD, FLOOR_SHORT, FILL_DRAINED, JUDGE_RC, JUDGE_WHY and FRESH_BOARD in F
//! promote-ready --state F ...     fill-day unless the pass's own fill already took every row (--drained, --started)
//! fill --state F ... -- ARGS      the `fill` verb: [--dry-run] [--json] [--wake]
//! fill-held-record --fresh V      after a real pass: how many passes in a row held their fill on a board behind origin

use super::op::Ops;
use super::picks::{day_rows, unjudged_rows};
use super::promote::{self, Rules};
use super::sys;
use super::{active, ledgers, snap, verbs};
use crate::ask::sys::{run, Opt};
use crate::call::{emit, need, say, Call};
use crate::dispatch_constants::DISPATCH_STARVED_MIN;
use crate::json::{self, Value};
use crate::queue::itemevent::chain_event;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Between the fields of the state file a call leaves for the bash that ran it.
const US: char = '\x1f';

const FLAGS: &[&str] = &[
    "--state",
    "--dry",
    "--fresh",
    "--judge-rc",
    "--nowait",
    "--batch",
    "--entry",
    "--pull-secs",
    "--wake-file",
    "--rounds",
    "--scratch",
    "--drained",
    "--started",
];

pub(super) const OPS: &Ops = &[
    ("fill-day", FLAGS, 0, |c| Fill::of(c)?.day_op()),
    ("promote-ready", FLAGS, 0, |c| Fill::of(c)?.ready_op()),
    ("judge-once", FLAGS, 0, |c| Fill::of(c)?.judge_op()),
    ("fill", FLAGS, 8, |c| {
        let words = c.words.clone();
        Fill::of(c)?.hand(&words)
    }),
    ("fill-held-record", &["--fresh"], 0, held_record_op),
];

/// One fill's inputs and what it leaves for the pass.
struct Fill {
    dry: bool,
    /// A pass asks the judge for one batch only; the rest is the board-save promote's.
    nowait: bool,
    batch: usize,
    /// The bash entry, which answers `judge-batch`.
    entry: String,
    pull_secs: String,
    wake_file: PathBuf,
    rounds: u32,
    scratch: String,
    /// stdin: the pass's gates and idle pools, as picks.rs reads them.
    frame: String,
    state_file: String,
    drained_in: bool,
    started: String,
    // What a fill leaves.
    fresh: String,
    judge_rc: Option<i32>,
    judge_why: String,
    filled: i64,
    short: String,
    drained: bool,
    held: String,
    queue_moved: bool,
    ran: bool,
}

impl Fill {
    fn of(c: &Call) -> Result<Fill, String> {
        let on = |f: &str| c.flag(f).unwrap_or("");
        let number = |f: &str| -> Result<usize, String> {
            on(f)
                .parse()
                .map_err(|_| format!("{}: {f} is a whole number", c.op))
        };
        Ok(Fill {
            dry: on("--dry") == "1",
            nowait: on("--nowait") == "1",
            batch: number("--batch")?,
            entry: on("--entry").to_string(),
            pull_secs: on("--pull-secs").to_string(),
            wake_file: PathBuf::from(on("--wake-file")),
            rounds: number("--rounds")? as u32,
            scratch: on("--scratch").to_string(),
            frame: c.stdin_text()?,
            state_file: need(c, "--state")?.to_string(),
            drained_in: !on("--drained").is_empty(),
            started: on("--started").to_string(),
            fresh: on("--fresh").to_string(),
            judge_rc: on("--judge-rc").parse().ok(),
            judge_why: String::new(),
            filled: 0,
            short: String::new(),
            drained: false,
            held: String::new(),
            queue_moved: false,
            ran: false,
        })
    }

    /// The pass's gates as load_gates read them, the part of the frame before its first separator.
    fn gates(&self) -> &str {
        self.frame.split('\x1d').next().unwrap_or("")
    }

    fn done(&self, rc: i32) -> Result<i32, String> {
        let flat = |s: &str| s.replace(['\n', US], " ");
        let rc_out = self.judge_rc.map(|r| r.to_string()).unwrap_or_default();
        let fields = [
            if self.ran {
                "1".to_string()
            } else {
                String::new()
            },
            self.filled.to_string(),
            flat(&self.held),
            flat(&self.short),
            if self.drained {
                "1".into()
            } else {
                String::new()
            },
            rc_out,
            flat(&self.judge_why),
            self.fresh.clone(),
            if self.queue_moved {
                "1".into()
            } else {
                String::new()
            },
        ];
        std::fs::write(&self.state_file, fields.join(&US.to_string()))
            .map_err(|e| format!("fill: {}: {e}", self.state_file))?;
        Ok(rc)
    }

    fn day_op(mut self) -> Result<i32, String> {
        let rc = self.day();
        self.done(rc)
    }

    fn judge_op(mut self) -> Result<i32, String> {
        let rc = self.judge_once();
        self.done(rc)
    }

    fn ready_op(mut self) -> Result<i32, String> {
        let rc = self.ready();
        self.done(rc)
    }

    /// stores_fresh board: the board's two stores hold origin as of now, asked once a process.
    /// <line> is logged once when the answer is no.
    fn fresh_board(&mut self, line: &str) -> bool {
        if self.fresh.is_empty() {
            let (a, b) = std::thread::scope(|s| {
                let secs = self.pull_secs.as_str();
                let sync = |extra: &'static [&'static str]| {
                    s.spawn(move || {
                        let mut words = vec!["timeout", secs, "store-sync"];
                        words.extend_from_slice(extra);
                        words.push("fresh");
                        run(
                            &words,
                            &Opt {
                                stdin: Some(""),
                                ..Opt::silent()
                            },
                        )
                        .ok()
                    })
                };
                let (a, b) = (sync(&[]), sync(&["--store", "notes"]));
                (a.join().unwrap_or(false), b.join().unwrap_or(false))
            });
            let ok = a && b;
            self.fresh = if ok { "yes" } else { "no" }.into();
            if !ok && !line.is_empty() {
                sys::logline(line);
            }
        }
        self.fresh == "yes"
    }

    /// The promote stage's hold, said as fill words, while it stops a fill.
    fn promote_held() -> Option<String> {
        let line = verbs::held_line("promote")?;
        let why = line.strip_prefix("held: ").unwrap_or(&line);
        Some(format!("promote is held, so no row is promoted ({why})"))
    }

    /// Judge the open rows no verdict covers, once a pass however many fills ask. A pass asks for one
    /// batch, so neither its starts nor its unit wait on a backlog, and wakes fleet-promote for the
    /// rest by the flag it watches, as a board save does. A dry run never judges. A budget stop is
    /// not a failed fill: the cached verdicts still pick, settle names the stop. A failed read of the
    /// rows is a failed judge, never "nothing to judge". One judge at a time across the pass and a
    /// promote on a board save, under `$DIR/.judge`: a pass never waits, the other judge has the rows.
    fn judge_once(&mut self) -> i32 {
        let mut rc = self.judge_rc.unwrap_or(0);
        if self.judge_rc.is_none() && !self.dry {
            let dir = sys::dir();
            let _ = std::fs::create_dir_all(&dir);
            if let Some(d) = self.wake_file.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let lock = File::options()
                .create(true)
                .append(true)
                .open(dir.join(".judge"))
                .ok();
            let got = lock.as_ref().is_some_and(|f| {
                if self.nowait {
                    f.try_lock().is_ok()
                } else {
                    f.lock().is_ok()
                }
            });
            if got {
                let (read, rows) = self.unjudged();
                rc = if read != 0 { 1 } else { self.judge(&rows) };
                self.judge_rc = Some(rc);
                // The wake counts the here-string's newline, so no row is one line.
                let count = rows.lines().count().max(1);
                if rc != sys_budget()
                    && self.nowait
                    && count > self.batch
                    && !agent_core::files::touch(&self.wake_file)
                {
                    say(
                        sys::TOOL,
                        &format!(
                            "judge: could not touch {}, so the rows past the first {} wait for the next pass or board save",
                            self.wake_file.display(),
                            self.batch
                        ),
                    );
                }
            } else {
                say(
                    sys::TOOL,
                    "judge: a promote on a board save is judging, so this pass goes on with the verdicts it has",
                );
            }
        }
        if rc == sys_budget() {
            0
        } else {
            rc
        }
    }

    /// The rows no verdict covers, as lines, and the read's exit.
    fn unjudged(&self) -> (i32, String) {
        // SAFETY: one thread runs here; fresh_board joins its scoped threads before this.
        unsafe { std::env::set_var("OFF_SAY", "1") };
        let got = unjudged_rows(&self.frame);
        unsafe { std::env::remove_var("OFF_SAY") };
        match got {
            Ok((rc, rows)) => (rc, lines_of(&rows)),
            Err(e) => {
                say(sys::TOOL, &e);
                (1, String::new())
            }
        }
    }

    /// The bash judge over `rows`: its exit, its reason kept for the settle line.
    fn judge(&mut self, rows: &str) -> i32 {
        if rows.is_empty() {
            return 0;
        }
        let why = std::env::temp_dir().join(format!("fill-judge-why.{}", std::process::id()));
        let why_s = why.display().to_string();
        let mut words = vec![self.entry.as_str(), "judge-batch", "--why-file", &why_s];
        if self.nowait {
            words.push("--nowait");
        }
        let ran = run(
            &words,
            &Opt {
                stdin: Some(rows),
                ..Opt::default()
            },
        );
        if !ran.out.is_empty() {
            emit(ran.out.trim_end_matches('\n'));
        }
        self.judge_why = std::fs::read_to_string(&why).unwrap_or_default();
        let _ = std::fs::remove_file(&why);
        ran.code
    }

    /// After every pass, promote every row the board offers, whatever held the pass's starts: only
    /// the promote hold and a board behind origin stop it, and promote never reads how deep the
    /// queue is. A pass whose own fill took every row and started nothing walks no second time
    /// (about 20 s for none, ar-7459); one that started sessions walks again.
    fn ready(&mut self) -> i32 {
        if self.drained_in && !self.started.starts_with(|c: char| ('1'..='9').contains(&c)) {
            say(
                sys::TOOL,
                "promote: this pass's fill took every row the board offers, so the board is not walked again",
            );
            return 0;
        }
        self.day()
    }

    /// Promote every row the day picks offer, `from: board:`, no count. A cleanup row's item is tagged
    /// `cleanup`, and every item `tier<N>`. `filled` counts the rows queued, never one promote
    /// refused (a dry run: the rows offered). `drained` is set when a real fill made every read, a
    /// refused row included. A failed judge call costs its own rows alone, and so does a failed read
    /// of the picks or of promote's rules: the other picks are promoted, then it returns 1.
    fn day(&mut self) -> i32 {
        self.ran = true;
        (self.filled, self.short, self.drained, self.held) =
            (0, String::new(), false, String::new());
        if self.hold() {
            return 0;
        }
        let mut rc = i32::from(self.judge_once() != 0);
        let (picked, mut unread) = self.read_picks(&mut rc);
        let projects = self.promote_all(&picked, &mut rc, &mut unread);
        // Empty while another judge holds the rows.
        self.drained = !self.dry && !unread && self.judge_rc.is_some();
        self.queue_moved = !self.dry && !picked.is_empty();
        self.floor_shortfall(&projects);
        rc
    }

    /// The promote hold stops a fill; then a real fill wants its board up to origin. True, said,
    /// when either holds.
    fn hold(&mut self) -> bool {
        self.held = Self::promote_held().unwrap_or_default();
        if self.held.is_empty()
            && !self.dry
            && !self.fresh_board("fill held: this store could not be brought up to origin, so its board may be behind")
        {
            self.held = "this store could not be brought up to origin, so no row is promoted from a board that may be behind".into();
        }
        if !self.held.is_empty() {
            say(sys::TOOL, &format!("fill: {}", self.held));
        }
        !self.held.is_empty()
    }

    /// The day picks, and whether a read of them failed (the fill then fails and is no drained board).
    fn read_picks(&self, rc: &mut i32) -> (Vec<Value>, bool) {
        let (rows, failed) = match day_rows(&self.frame) {
            Ok((read, rows)) => (rows, read != 0),
            Err(e) => {
                say(sys::TOOL, &e);
                (Vec::new(), true)
            }
        };
        if failed {
            *rc = 1;
            say(sys::TOOL, "fill: the open rows could not all be read, so a ready row may still be on the board");
        }
        (rows, failed)
    }

    /// Promote each pick (a dry run says it would); the projects of the rows taken, a space after each.
    fn promote_all(&mut self, picked: &[Value], rc: &mut i32, unread: &mut bool) -> String {
        let (mut projects, mut rules) = (String::new(), None);
        for c in picked {
            if self.dry {
                println!("would queue: {}", offered(c));
            } else {
                let pl = c.str_at("pool_idle");
                if !pl.is_empty() {
                    sys::logline(&format!(
                        "rank term idle pool {pl}: {} {} row {}",
                        c.str_at("project"),
                        c.str_at("owner"),
                        c.str_at("key")
                    ));
                }
                let rules = rules.get_or_insert_with(Rules::load);
                let Ok(rules) = rules.as_ref() else {
                    (*rc, *unread) = (1, true);
                    continue;
                };
                match promote::pick(c, &row_tags(c), self.gates(), rules) {
                    None => continue,
                    Some(said) if !said.is_empty() => println!("{said}"),
                    Some(_) => {}
                }
            }
            self.filled += 1;
            projects.push_str(&format!("{} ", c.str_at("project")));
        }
        projects
    }

    /// At the end of a fill, given the projects of the rows it promoted: for each class of
    /// project_gaps still under its min_live, say and log one line per project naming the shortfall
    /// and why that project's open rows could not fill it (ar-6532: trader sat at 0 of min_live 2
    /// for days, and no pass said why). The reasons are counted from the last pass's candidates
    /// snapshot, each open row once under its first reason. Each line is a dispatch `floor-short`
    /// chain event when its count changed. Reporting only: no gate, hold or judge rule reads it.
    fn floor_shortfall(&mut self, filled: &str) {
        let shorts_file = state_file("floor-shorts.tsv");
        let mut shorts = String::new();
        for line in self.project_gaps() {
            let mut words = line.split_whitespace();
            let Some(gap) = words.next() else { continue };
            let ps: Vec<&str> = words.collect();
            let have: usize = ps
                .iter()
                .map(|p| filled.split_whitespace().filter(|f| f == p).count())
                .sum();
            // A real pass queued what it promoted, so project_gaps is already net of it.
            let short = if self.dry {
                gap.parse::<i64>().unwrap_or(0) - have as i64
            } else {
                gap.parse::<i64>().unwrap_or(0)
            };
            if short <= 0 {
                continue;
            }
            for p in &ps {
                let why = candidates_why(&state_file("candidates.jsonl"), p);
                let line = format!(
                    "{p} still {short} under its min_live, this fill promoted {have} for its class: {why}"
                );
                if !self.short.is_empty() {
                    self.short.push_str("; ");
                }
                self.short.push_str(&line);
                say(sys::TOOL, &line);
                shorts.push_str(&format!(" {p}"));
                if !self.dry && ledgers::mark_file(&shorts_file, p, &short.to_string()) {
                    chain_event("dispatch", "floor-short", p, &line, &[("--by", sys::TOOL)]);
                }
            }
        }
        // Drop the stamps of every project not still short, so a floor that falls short again writes
        // a new event. A dry run keeps them.
        if !self.dry {
            if let Err(e) = ledgers::keep_file(&shorts_file, &shorts) {
                say(sys::TOOL, &e);
            }
        }
    }

    /// One `<gap> <project>...` line per class that names `projects` and sets a min_live, while its
    /// projects' live and runnable items together are fewer than that min_live. Nothing when the
    /// mix is off or either read fails.
    fn project_gaps(&self) -> Vec<String> {
        let mix = sys::queue_read(&["mix", "--json"]);
        // The active list reads every item's gates, so a mix that is off never asks for it.
        if !mix.ok() {
            return Vec::new();
        }
        // A pass's own snapshot of the active list (ACTIVE_SNAP, set even when empty) wins over a read.
        let (code, items) = match std::env::var("ACTIVE_SNAP") {
            Ok(snap) => (0, snap),
            Err(_) => snap::active(&self.scratch),
        };
        if code != 0 {
            return Vec::new();
        }
        let Some(mix) = json::values(&mix.out).into_iter().next() else {
            return Vec::new();
        };
        active::project_gaps(&mix, &json::values(&items))
    }

    /// The verb by hand: promote every pick into the queue, no gate. `--dry-run` is the order a pass
    /// would promote rows in, with no judge call and no write: `ready` rows are the day picks (cached
    /// verdicts only, a live area skipped, tier-3 rows included), then `unjudged` rows, which no
    /// current verdict covers and the next pass judges first; status 1 when a read failed, with the
    /// rows that were read. `--wake`: the board-save promote.
    fn hand(mut self, words: &[String]) -> Result<i32, String> {
        let (mut dry, mut json, mut wake) = (false, false, false);
        for w in words {
            match w.as_str() {
                "--dry-run" => dry = true,
                "--json" => json = true,
                "--wake" => wake = true,
                _ => {
                    say(sys::TOOL, &format!("fill: unknown argument: {w}"));
                    return self.done(2);
                }
            }
        }
        self.dry = false;
        if wake {
            if dry {
                say(sys::TOOL, "fill: --wake takes no --dry-run");
                return self.done(2);
            }
            let rc = self.wake();
            return self.done(rc);
        }
        if !dry {
            let _ = std::fs::create_dir_all(sys::dir());
            let lock = OpenOptions::new()
                .create(true)
                .append(true)
                .open(sys::dir().join(".lock"))
                .ok();
            if lock.as_ref().is_none_or(|f| f.try_lock().is_err()) {
                say(sys::TOOL, "fill: another pass is running");
                return self.done(0);
            }
            let rc = self.day();
            return self.done(rc);
        }
        let rc = self.listing(json);
        self.done(rc)
    }

    /// `--dry-run`: the day picks, then the rows no verdict covers, as lines or JSON; 1 when a read failed.
    fn listing(&self, json: bool) -> i32 {
        let mut rc = 0;
        let mut read = |got: Result<(i32, Vec<Value>), String>| match got {
            Ok((r, rows)) => {
                rc |= r;
                rows
            }
            Err(e) => {
                say(sys::TOOL, &e);
                rc = 1;
                Vec::new()
            }
        };
        let ready = read(day_rows(&self.frame));
        let unj = read(unjudged_rows(&self.frame));
        let rc = i32::from(rc != 0);
        if rc != 0 {
            say(
                sys::TOOL,
                "fill: the open rows could not all be read, so rows may be missing here",
            );
        }
        if json {
            for (rows, state) in [(&ready, "ready"), (&unj, "unjudged")] {
                for r in rows {
                    let mut r = r.clone();
                    r.put("state", Value::Str(state.into()));
                    println!("{}", r.to_json());
                }
            }
            return rc;
        }
        if let Some(held) = Self::promote_held() {
            println!(
                "fill: {}",
                held.replace("no row is promoted", "a fill would promote none of these")
            );
        }
        if ready.is_empty() && unj.is_empty() && rc != 1 {
            println!("fill: no open row to promote");
            return 0;
        }
        for r in &ready {
            println!("ready     {}", offered(r));
        }
        for r in &unj {
            println!(
                "unjudged  {} ({}) {}: {}",
                cell(r, "project"),
                cell(r, "stage"),
                cell(r, "owner"),
                cell(r, "key")
            );
        }
        rc
    }

    /// `fill --wake`, run by agentctl@fleet-promote on each board save: the pass's promote on the
    /// event, so a row that turns ready is queued in about a minute, not at the next timed pass;
    /// that pass stays as the resync. Never under the pass's `.lock`: a kick that finds it held
    /// stands down. Its own `.promote` keeps one at a time, `.judge` keeps it off the pass's judge,
    /// and agent-queue add refuses a second live item for a row. A save during a round gets one more,
    /// `rounds` at most; the pass reads one later.
    fn wake(&mut self) -> i32 {
        let _ = std::fs::create_dir_all(sys::dir());
        let lock = OpenOptions::new()
            .create(true)
            .append(true)
            .open(sys::dir().join(".promote"))
            .ok();
        if lock.as_ref().is_none_or(|f| f.try_lock().is_err()) {
            outcome("NOOP", "promote: another promote is running");
            return 0;
        }
        let (mut round, mut promoted) = (0, 0);
        while round < self.rounds {
            round += 1;
            let seen = mtime(&self.wake_file);
            (
                self.judge_rc,
                self.filled,
                self.drained,
                self.held,
                self.drained_in,
            ) = (None, 0, false, String::new(), false);
            let rc = self.ready();
            promoted += self.filled;
            if rc != 0 {
                outcome(
                    "FAILED",
                    &format!(
                        "promote: {promoted} row(s) queued, but {}",
                        judge_failed(&self.judge_why)
                    ),
                );
                return 1;
            }
            if !self.held.is_empty() {
                outcome("NOOP", &format!("promote: {}", self.held));
                return 0;
            }
            if mtime(&self.wake_file) == seen {
                break;
            }
        }
        if promoted > 0 {
            outcome(
                "WORKED",
                &format!("promote: {promoted} row(s) queued on a board save"),
            );
        } else {
            outcome("NOOP", "promote: a board save queued no row");
        }
        0
    }
}

/// EX_BUDGET: a budget stop, which is no failed fill.
fn sys_budget() -> i32 {
    crate::EX_TEMPFAIL
}

fn lines_of(rows: &[Value]) -> String {
    rows.iter()
        .map(|r| r.to_json())
        .collect::<Vec<_>>()
        .join("\n")
}

/// jq's string interpolation of a field: a string raw, null as `null`.
fn cell(r: &Value, key: &str) -> String {
    r.at(key).text()
}

/// `<project> (<stage>) <owner>, <worker>, <area>, <priority>: <key> [<why>]`, a pick as it is said.
fn offered(r: &Value) -> String {
    let why = match r.at("why") {
        Value::Null | Value::Bool(false) => String::new(),
        v => v.text(),
    };
    format!(
        "{} ({}) {}, {}, {}, {}: {} [{why}]",
        cell(r, "project"),
        cell(r, "stage"),
        cell(r, "owner"),
        cell(r, "worker"),
        cell(r, "area"),
        cell(r, "priority"),
        cell(r, "key")
    )
}

/// A pick's item tags: `cleanup` for a cleanup row, `tier<N>` for a tiered one.
fn row_tags(r: &Value) -> String {
    let mut tags = Vec::new();
    if r.at("cleanup").as_f64() == Some(0.0) {
        tags.push("cleanup".to_string());
    }
    match r.at("tier") {
        Value::Null | Value::Bool(false) => {}
        t => tags.push(format!("tier{}", t.text())),
    }
    tags.join(" ")
}

/// A file's modification time, None when it cannot be read.
pub fn mtime(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// The words a pass whose judge failed carries, with the judge's own reason.
fn judge_failed(why: &str) -> String {
    let why = if why.is_empty() {
        "the open rows could not all be read: agentctl logs fleet-dispatch"
    } else {
        why
    };
    format!("could not judge the new rows ({why})")
}

/// The fleet-promote unit's own outcome, never the pass's (settle, KICK); by hand (no AGENTCTL_NAME) it publishes nothing.
fn outcome(verdict: &str, words: &str) {
    say(sys::TOOL, &format!("fill --wake: {words}"));
    if let Some(name) = crate::env_set("AGENTCTL_NAME") {
        crate::proof::outcome(&crate::proof::Env::from_env(), &name, verdict, words, &[]);
    }
}

/// Why `project`'s open rows could not fill its floor: the last pass's candidates, each open row
/// once under its first reason (a read of the snapshot costs nothing, a live suggest seconds a pass).
fn candidates_why(file: &Path, project: &str) -> String {
    let Ok(text) = std::fs::read_to_string(file) else {
        return "no candidates snapshot yet".into();
    };
    if text.is_empty() {
        return "no candidates snapshot yet".into();
    }
    let unread = || "the last pass's candidates could not be read".to_string();
    let Some(rows) = json::slurp(&text, "candidates").ok() else {
        return unread();
    };
    let mut cats: Vec<String> = Vec::new();
    for r in rows
        .iter()
        .filter(|r| r.at("project").as_str() == Some(project))
    {
        match r.at("blocked").items().first() {
            None | Some(Value::Null) => {
                cats.push("eligible but ranked out (area, rank or share)".into())
            }
            Some(Value::Str(s)) => cats.push(reason_class(s)),
            Some(_) => return unread(),
        }
    }
    cats.sort();
    let mut groups: Vec<(usize, String)> = Vec::new();
    for c in cats.iter() {
        match groups.last_mut() {
            Some((n, last)) if last == c => *n += 1,
            _ => groups.push((1, c.clone())),
        }
    }
    let counted = groups
        .iter()
        .map(|(n, c)| format!("{n} {c}"))
        .collect::<Vec<_>>()
        .join(", ");
    let counted = if counted.is_empty() {
        "none".to_string()
    } else {
        counted
    };
    format!(
        "{} open rows (last pass): {counted}",
        rows.iter()
            .filter(|r| r.at("project").as_str() == Some(project))
            .count()
    )
}

/// A blocked reason as the shortfall line groups it.
fn reason_class(s: &str) -> String {
    if s.starts_with("waits on") {
        "waits on a gate or an ask".into()
    } else if s.starts_with("a parent") {
        "a parent with open children".into()
    } else if s.starts_with("judge") {
        "judge skip".into()
    } else if s.starts_with("tier") {
        "tier gate".into()
    } else {
        json::head(s.split(':').next().unwrap_or(s), 40).to_string()
    }
}

/// fill-held-record --fresh V: after a real pass, under its lock, the count of passes in a row whose
/// fill held on a board behind origin (`no`), with the first one's time and this pass's; a pass whose
/// board was fresh writes 0, and one that read no board (a promote hold) leaves the record as it
/// is. starved reads it. 2026-12-08: 33 passes in a row held their fill from 04:54 while starts went
/// on, so nothing paged and the queue drained to 5.
fn held_record_op(c: &Call) -> Result<i32, String> {
    let file = state_file("fill-held");
    let prev = std::fs::read_to_string(&file).unwrap_or_default();
    let Some(next) = held_next(
        &prev,
        need(c, "--fresh")?,
        crate::clock::now(),
        DISPATCH_STARVED_MIN,
    ) else {
        return Ok(0);
    };
    if let Some(d) = file.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if agent_core::files::replace(&file, &next).is_err() {
        say(
            sys::TOOL,
            &format!("fill: could not write {}", file.display()),
        );
    }
    Ok(0)
}

/// The record after a pass: `<passes> <first epoch> <last epoch>`. A run whose last pass is over
/// `min` minutes old starts again at the next held one: the passes stopped or read no board between,
/// or the lease was on another host.
fn held_next(prev: &str, fresh: &str, now: i64, min: i64) -> Option<String> {
    if fresh.is_empty() {
        return None;
    }
    let (mut n, mut first) = (0, now);
    if fresh == "no" {
        let f: Vec<i64> = prev
            .split_whitespace()
            .filter_map(|w| w.parse().ok())
            .collect();
        if let [was, was_first, last] = f[..] {
            if was >= 1 && last >= now - min * 60 {
                (n, first) = (was, was_first);
            }
        }
        n += 1;
    }
    Some(format!("{n} {first} {now}\n"))
}

/// A file under this machine's dispatch state.
fn state_file(name: &str) -> PathBuf {
    Path::new(&sys::state()).join(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_run_counts_up_and_a_stale_or_fresh_one_starts_again() {
        let min = 60;
        assert_eq!(held_next("", "no", 1000, min).unwrap(), "1 1000 1000\n");
        assert_eq!(
            held_next("2 500 900", "no", 1000, min).unwrap(),
            "3 500 1000\n"
        );
        // NEGATIVE CONTROLS: a last pass over the window old, a fresh board, no board read, a damaged record
        assert_eq!(
            held_next("2 500 100", "no", 5000, min).unwrap(),
            "1 5000 5000\n"
        );
        assert_eq!(
            held_next("2 500 900", "yes", 1000, min).unwrap(),
            "0 1000 1000\n"
        );
        assert!(held_next("2 500 900", "", 1000, min).is_none());
        assert_eq!(
            held_next("x 500 900", "no", 1000, min).unwrap(),
            "1 1000 1000\n"
        );
        assert_eq!(
            held_next("0 500 900", "no", 1000, min).unwrap(),
            "1 1000 1000\n"
        );
    }

    #[test]
    fn a_pick_is_tagged_by_its_cleanup_and_tier() {
        let tags = |j: &str| row_tags(&json::parse(j).unwrap());
        assert_eq!(tags(r#"{"cleanup":0,"tier":2}"#), "cleanup tier2");
        assert_eq!(tags(r#"{"tier":0}"#), "tier0");
        // NEGATIVE CONTROLS: a row that is no cleanup row, one with no tier
        assert_eq!(tags(r#"{"cleanup":1}"#), "");
        assert_eq!(tags(r#"{"cleanup":null,"tier":null}"#), "");
    }

    #[test]
    fn a_pick_is_said_as_the_dry_run_names_it() {
        let r = json::parse(r#"{"project":"p","stage":"dev","owner":"agent","worker":"w","area":"a","priority":"high","key":"p-1"}"#).unwrap();
        assert_eq!(offered(&r), "p (dev) agent, w, a, high: p-1 []");
        // NEGATIVE CONTROL: a field the candidate lacks reads null, as jq's interpolation did
        let r = json::parse(r#"{"project":"p","why":"first"}"#).unwrap();
        assert_eq!(offered(&r), "p (null) null, null, null, null: null [first]");
    }

    #[test]
    fn blocked_reasons_group_as_the_shortfall_line_counts_them() {
        let s = crate::test_util::Scratch::new("fill-why");
        let f = s.0.join("candidates.jsonl");
        let rows = [
            r#"{"project":"t","blocked":["waits on after/ar-1"]}"#,
            r#"{"project":"t","blocked":["waits on an ask"]}"#,
            r#"{"project":"t","blocked":null}"#,
            r#"{"project":"t","blocked":["tier 3 needs a human"]}"#,
            r#"{"project":"u","blocked":["judge: skipped"]}"#,
        ];
        std::fs::write(&f, rows.join("\n")).unwrap();
        assert_eq!(
            candidates_why(&f, "t"),
            "4 open rows (last pass): 1 eligible but ranked out (area, rank or share), 1 tier gate, 2 waits on a gate or an ask"
        );
        // NEGATIVE CONTROLS: a project with no row, no file, an empty file, a file that is no JSON
        assert_eq!(candidates_why(&f, "x"), "0 open rows (last pass): none");
        assert_eq!(
            candidates_why(&s.0.join("none"), "t"),
            "no candidates snapshot yet"
        );
        std::fs::write(&f, "").unwrap();
        assert_eq!(candidates_why(&f, "t"), "no candidates snapshot yet");
        std::fs::write(&f, "{").unwrap();
        assert_eq!(
            candidates_why(&f, "t"),
            "the last pass's candidates could not be read"
        );
    }

    #[test]
    fn a_failed_judge_says_its_own_reason_or_where_to_look() {
        assert_eq!(
            judge_failed("no policy"),
            "could not judge the new rows (no policy)"
        );
        assert!(judge_failed("").ends_with("agentctl logs fleet-dispatch)"));
    }
}
