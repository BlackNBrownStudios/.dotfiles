//! One pass and everything a mode of it does with the rows: the table's rows, the `--json` rows, the
//! close row, the state document `--write` replaces (write.rs, which publishes it: publish.rs) and
//! the tick (tick.rs holds its rules, watch.rs its locked sweep). The pass itself is `store collect`
//! run as a child in its own process group over a scratch dir (child.rs), so an interrupt ends every
//! process of the pass before the dir goes.

mod child;
pub mod publish;
mod watch;
mod write;

use super::board::{self, Joins};
use super::collect::{append, cpu_ms, text_of, Cpu, Prof};
use super::{browsers, close, health, tick, views};
use crate::ask::sys::{self, Opt};
use crate::clock::now;
use crate::hosts::{self, lease_tool};
use crate::json::Value;
use crate::shepherd::marks::Ledger;
use crate::signals;
pub(super) use child::Scratch;
use std::collections::BTreeSet;
use std::path::Path;
use std::time::Instant;

/// What to do with the pass's rows.
#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    /// The table, straight from the rows.
    Rows,
    /// The rows as `--json` objects.
    Json,
    /// `--json`, and the state document replaced.
    Write,
    /// The scheduled pass: fetch, log what moved, prune, write, reap browsers.
    Tick,
    /// The close report of the session that asks to close.
    Close,
}

/// The agent browsers a tick closes.
pub struct Browsers<'a> {
    pub proc: &'a str,
    pub root: &'a str,
    pub rule: browsers::Rule,
}

/// The settings a pass reads beside collect's own.
pub struct Cfg<'a> {
    pub ledger: Ledger<'a>,
    pub takeovers: &'a str,
    pub bench: &'a str,
    /// Err in this and the two below is a mistyped setting: it fails the one step that reads it.
    pub grace_h: Result<i64, String>,
    pub order: &'a str,
    pub finished: &'a str,
    pub progress: &'a str,
    pub idle_min: &'a str,
    pub overdue_floor: Result<Value, String>,
    /// The session asking to close itself, or empty.
    pub close_self: &'a str,
    /// The settings of the close verdict each `--json` row gets (close.rs); Err is a mistyped
    /// threshold, which fails the steps that give rows their verdict.
    pub verdict: Result<close::Cfg, String>,
    pub browsers: Result<Browsers<'a>, String>,
}

/// This machine holds the fleet lease, as it last read it (no network): `fleet-lease held` exits 0.
pub fn lease_held() -> bool {
    sys::run(&[&lease_tool(), "held"], &Opt::silent()).ok()
}

/// A source the pass could not read, named in the state document; a note that cannot be written (the
/// scratch dir is already gone) is dropped.
fn unreadable(scratch: &Path, source: &str) {
    let _ = append(&scratch.join("unreadable"), source);
}

/// The line that waits on the sources `named` (one a line) that `who` could not read, `what` for.
pub(super) fn unread(who: &str, named: &str, what: &str) -> String {
    let named: BTreeSet<&str> = named.lines().collect();
    let named = named.into_iter().collect::<Vec<_>>().join(",");
    format!("after: this {who} could not read {named}{what}; ask again once it reads")
}

/// Run one pass and `mode` over its rows; the exit code.
pub fn run(cfg: &Cfg, mode: Mode) -> Result<i32, String> {
    // The unit's ExecCondition gates the scheduled tick; this gates a hand run. The ledger is the
    // fleet's one copy (shepherd/ in the ~/.agent store) and fleet_sessions.prom a singleton: a hand
    // tick on razer-laptop wrote its rows over the holder's watch.state, logged every fleet-home
    // session gone, and the store merge stuck on it (2026-11-21, ar-3439).
    if mode == Mode::Tick && !lease_held() {
        eprintln!("fleet-sessions: tick skipped: this machine does not hold the fleet lease (fleet-lease status)");
        return Ok(0);
    }
    let started = now();
    let timer = (mode == Mode::Tick).then(Timer::start).flatten();
    let scratch = Scratch::new()?;
    signals::catch(&[signals::SIGHUP, signals::SIGINT, signals::SIGTERM]);
    let done = pass(cfg, mode, &scratch.0, started);
    let signal = signals::caught();
    if let Some(t) = &timer {
        // The run that times out is the one whose stages matter, so it is summed too (ar-8456).
        t.summary(signal.map_or("took", |_| "was stopped after"));
    }
    signal.map_or(done, |sig| Ok(128 + sig))
}

fn pass(cfg: &Cfg, mode: Mode, scratch: &Path, started: i64) -> Result<i32, String> {
    let prof = Prof::from_env();
    // Read once and handed on: the collect child, the workers' push and each of its ssh calls read it.
    let roster = hosts::roster_text();
    let rows = prof.step("collect", Cpu::Process, || {
        child::collect(cfg.close_self, scratch, &roster, mode == Mode::Tick)
    });
    if signals::caught().is_some() {
        return Ok(0);
    }
    // A collect that failed built no rows, which is no fact about any session: every row is blind,
    // so tick keeps the last state and close --self waits (tick.rs keep_blind's `*`).
    let rows = rows.unwrap_or_else(|why| {
        eprintln!("fleet-sessions: {why}");
        unreadable(scratch, "collect");
        let _ = append(&scratch.join("blind"), "*");
        String::new()
    });
    match mode {
        Mode::Rows => print_lines(&views::fresh_table(&rows, cfg.order).join("\n")),
        Mode::Json => match json_rows(cfg, scratch, &rows) {
            Some(json) => print_lines(&json),
            None => return Ok(1),
        },
        Mode::Close => return Ok(close_row(cfg, scratch, &rows)),
        Mode::Write => {
            let eta = eta(cfg, scratch);
            return Ok(write::state(
                cfg, scratch, started, &rows, &eta, &roster, true,
            ));
        }
        Mode::Tick => return Ok(tick_rows(cfg, scratch, started, &rows, &roster, &prof)),
    }
    Ok(0)
}

fn print_lines(text: &str) {
    if !text.is_empty() {
        crate::call::emit(text);
    }
}

/// The rows as `--json` objects (board.rs), each with its close verdict (close.rs). A takeover
/// ledger that cannot be read is named unreadable and read as none; a row that fails is said and
/// left out. None, said, when rows went in and no row came out, or the verdict's settings are
/// mistyped: that is a failed read, not an empty fleet.
fn json_rows(cfg: &Cfg, scratch: &Path, rows: &str) -> Option<String> {
    if rows.is_empty() {
        return Some(String::new());
    }
    let mut joins = Joins::default();
    joins.read_closed(cfg.ledger.closed);
    joins.read_blind(&scratch.join("blind"));
    if !cfg.takeovers.is_empty() && joins.read_pages(Path::new(cfg.takeovers)).is_err() {
        unreadable(scratch, &format!("takeover ledger {}", cfg.takeovers));
    }
    let (objects, failed) = board::json_rows(&format!("{rows}\n"), &joins);
    for why in &failed {
        eprintln!("fleet-sessions: json-rows: {why}");
    }
    verdicts(objects, &cfg.verdict)
}

/// The `--json` objects, each with its close verdict, one a line; None, said, for a verdict whose
/// settings are mistyped or for objects in and no row out.
fn verdicts(objects: Vec<String>, verdict: &Result<close::Cfg, String>) -> Option<String> {
    let verdict = match verdict {
        Ok(v) => v,
        Err(why) => {
            eprintln!("fleet-sessions: json-rows: {why}");
            return None;
        }
    };
    let input: String = objects.into_iter().map(|l| l + "\n").collect();
    let (out, bad) = close::add_all(&input, verdict);
    if let Some(why) = bad {
        eprintln!("fleet-sessions: json-rows: {why}");
    }
    if out.is_empty() {
        eprintln!("fleet-sessions: json-rows: no row came through the close verdict");
        return None;
    }
    Some(out.join("\n"))
}

/// `close --self`: the asking session's own row and its verdict (views::close_report). No such session
/// exits 2; a source it reads failed this pass, which `after:` says, exits 1.
fn close_row(cfg: &Cfg, scratch: &Path, rows: &str) -> i32 {
    let me = cfg.close_self;
    let Some(row) = rows.lines().find(|r| r.split('\t').nth(2) == Some(me)) else {
        eprintln!("fleet-sessions: no live session {me}");
        return 2;
    };
    if text_of(&scratch.join("blind"))
        .lines()
        .any(|l| l == me || l == "*")
    {
        crate::call::emit(unread("pass", &text_of(&scratch.join("unreadable")), ""));
        return 1;
    }
    let json = json_rows(cfg, scratch, row).and_then(|j| crate::json::parse(&j));
    let Some(row) = json else {
        return 1;
    };
    let report = views::close_report(&row);
    print_lines(&report.out.join("\n"));
    report.code
}

/// fleet-bench's `eta --json` lines (kept for the overdue rule) and the eta cells of them
/// (tick.rs eta_cells). No bench, or a failed read, is no estimate: the column reads `-`.
struct Eta {
    raw: String,
    cells: String,
}

fn eta(cfg: &Cfg, scratch: &Path) -> Eta {
    let ran = sys::run(&[cfg.bench, "eta", "--json"], &Opt::quiet());
    if !ran.ok() {
        unreadable(scratch, "fleet-bench eta");
    }
    let raw = format!("{}\n", ran.out.trim_end_matches('\n'));
    let cells = tick::eta_cells(&raw, &crate::clock::local_day(now()))
        .into_iter()
        .map(|l| l + "\n")
        .collect();
    Eta { raw, cells }
}

/// The tick over its rows. It logs what moved since the last tick to watch.log, keeps watch.state
/// for the next compare, writes the state document, and closes the agent's idle and surplus
/// Playwright browsers (browsers.rs; ar-6856). git, gh and the transcripts have no change event to
/// await, so fleet-state.timer runs it every minute; a pass costs about 12s of gh and git.
fn tick_rows(
    cfg: &Cfg,
    scratch: &Path,
    started: i64,
    rows: &str,
    roster: &str,
    prof: &Prof,
) -> i32 {
    let eta = prof.step("eta", Cpu::Process, || eta(cfg, scratch));
    let cells = scratch.join("cells");
    let wrote = prof.step("cells", Cpu::Process, || {
        let lines = board::board_cells(&format!("{rows}\n"), cfg.order, &eta.cells);
        let text: String = lines.into_iter().map(|l| l + "\n").collect();
        std::fs::write(&cells, text).map_err(|e| format!("{}: {e}", cells.display()))
    });
    // A signal ends the tick at the next step, so nothing is built from a child it killed.
    if signals::caught().is_some() {
        return 0;
    }
    // A moved lease ends the tick: another machine's pass owns the ledger now.
    let blind = scratch.join("blind");
    // Cells cut short by a full disk would read as sessions gone, so no sweep runs over them.
    let swept = wrote
        .and_then(|()| cfg.grace_h.clone())
        .and_then(|grace_h| watch::sweep(&cfg.ledger, &cells, &blind, grace_h));
    match swept {
        Ok(false) => return 0,
        Ok(true) => (),
        Err(why) => eprintln!("fleet-sessions: tick-log: {why}"),
    }
    prof.step("release", Cpu::Process, || {
        cfg.ledger.release_left(rows);
        cfg.ledger.release_green(&health::green_mains(scratch));
    });
    // A write that failed has said so, and the next tick writes again; the browsers still close.
    prof.step("write_state", Cpu::Process, || {
        write::state(cfg, scratch, started, rows, &eta, roster, false)
    });
    if signals::caught().is_some() {
        return 0;
    }
    match &cfg.browsers {
        Ok(b) => prof.step("browsers", Cpu::Process, || {
            browsers::reap(Path::new(b.proc), b.root, b.rule, now())
        }),
        Err(why) => {
            eprintln!("fleet-sessions: browsers: {why}");
            return 1;
        }
    }
    0
}

/// The one line a tick that profiles (FLEET_SESSIONS_PROFILE, which fleet-state.service sets) ends
/// on, in the journal: its wall and CPU time and each step's, so which stage grew is read there, not
/// guessed (ar-6797, ar-7540, ar-8456).
struct Timer {
    profile: std::path::PathBuf,
    offset: usize,
    t0: Instant,
}

impl Timer {
    fn start() -> Option<Timer> {
        let profile = std::env::var_os("FLEET_SESSIONS_PROFILE").filter(|p| !p.is_empty())?;
        let profile = std::path::PathBuf::from(profile);
        let offset = std::fs::metadata(&profile).map_or(0, |m| m.len() as usize);
        Some(Timer {
            profile,
            offset,
            t0: Instant::now(),
        })
    }

    fn summary(&self, verb: &str) {
        let all = std::fs::read(&self.profile).unwrap_or_default();
        let steps = String::from_utf8_lossy(all.get(self.offset..).unwrap_or_default());
        let wall = self.t0.elapsed().as_millis() as u64;
        eprintln!("{}", summary(&steps, wall, cpu_ms(Cpu::Process), verb));
    }
}

/// The tick's line from the profile lines of its own run (`<step>\t<wall ms>\t<cpu ms>`): each step
/// in the order it first ended, summed over its runs, with xN for one that ran N times (a per-row
/// step, once per row).
fn summary(steps: &str, wall_ms: u64, cpu_ms: u64, verb: &str) -> String {
    let mut seen: Vec<(&str, u64, u64, u64)> = Vec::new();
    for line in steps.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        let [name, wall, cpu] = f[..] else { continue };
        let (wall, cpu) = (wall.parse().unwrap_or(0), cpu.parse().unwrap_or(0));
        match seen.iter_mut().find(|s| s.0 == name) {
            Some(s) => (s.1, s.2, s.3) = (s.1 + 1, s.2 + wall, s.3 + cpu),
            None => seen.push((name, 1, wall, cpu)),
        }
    }
    let secs = |ms: u64| ms as f64 / 1000.0;
    let mut out = format!(
        "fleet-sessions: tick {verb} {:.1}s wall {:.1}s cpu; per step, wall/cpu s:",
        secs(wall_ms),
        secs(cpu_ms)
    );
    for (name, n, wall, cpu) in seen {
        let times = if n > 1 {
            format!("x{n}")
        } else {
            String::new()
        };
        out += &format!(" {name}{times} {:.1}/{:.1}", secs(wall), secs(cpu));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_row_gets_its_close_verdict_and_no_row_out_is_a_failed_read() {
        let cfg = || {
            Ok(close::Cfg {
                idle_close: Value::Num(60.0),
                chat_close_h: Value::Num(24.0),
                keep_hand_open: false,
                asker: String::new(),
            })
        };
        let row = r#"{"bucket":"DONE","idle_min":90,"age_min":300,"blockers":[],"labels":[]}"#;
        let out = verdicts(vec![row.into(), row.into()], &cfg()).unwrap();
        assert_eq!(out.lines().count(), 2);
        assert!(out.contains(r#""verdict":"now""#), "{out}");
        // negative controls: a mistyped threshold, and objects in with none out, are no empty fleet
        assert!(verdicts(vec![row.into()], &Err("x".into())).is_none());
        assert!(verdicts(vec!["{".into()], &cfg()).is_none());
    }

    #[test]
    fn the_tick_line_sums_each_step_in_the_order_it_first_ended() {
        let steps = "sources\t7100\t7000\ngit\t600\t500\ngit\t400\t300\nbad line\nremote@razer-laptop\t5200\t100\nrows\t30100\t70200\n";
        assert_eq!(
            summary(steps, 38200, 79100, "took"),
            "fleet-sessions: tick took 38.2s wall 79.1s cpu; per step, wall/cpu s: sources 7.1/7.0 gitx2 1.0/0.8 remote@razer-laptop 5.2/0.1 rows 30.1/70.2"
        );
        // negative control: no step recorded leaves the totals alone
        assert_eq!(
            summary("", 100, 0, "was stopped after"),
            "fleet-sessions: tick was stopped after 0.1s wall 0.0s cpu; per step, wall/cpu s:"
        );
    }
}
