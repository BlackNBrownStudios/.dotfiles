//! `fleet-sessions empty-wakes`, the Stop hook (stop-post.d/86-empty-wakes.cmd): a session that
//! keeps waking on empty Monitor expiries is told to stop re-arming.
//!
//! A Monitor expires every 30 minutes at most, and its expiry is a turn that re-reads the whole
//! context. A session that re-arms a watch nothing arrives on spends a turn every half hour doing
//! nothing, and each turn resets its quiet clock, so no close timer fires and a kept row (`manual`
//! or `stay`) is skipped by the shepherd: 2026-11-22 a coordinator re-armed one 58 times over 29h
//! (about $7) while it waited on a validation ask the answer would have delivered by itself.
//!
//! Counts the trailing wakes since the last real prompt (the human, a peer message, a background
//! event with content) that were a "Monitor expired ... with no events" notice. A compaction, a
//! skill load and a Stop-hook note neither count nor reset. At MAX it labels the
//! session `spinning` (the Sessions board shows it) and blocks each such wake's turn end once with
//! the step to take; from twice that, once a block of this run was given and did not take, it
//! pages the human once per run (markers in EMPTY_WAKE_STATE, cleared with the label). A
//! coordinator is not exempt: its watch is a background `coord-watch --until` with no expiry, so a
//! Monitor still expiring on it is the old loop (2026-11-23: four coordinators at 4 to 221
//! expiries each, all waiting on asks), and its block names that arm. A real prompt that resets
//! the count removes `spinning`. Always exits 0.

use super::conf::Conf;
use crate::shepherd::marks::{Ledger, Live};
use fleet_base::json::{self, Value};
use std::fs;
use std::io::{IsTerminal, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Expiries in a row before the session reads as spinning: two hours of 30 minute expiries with
/// nothing delivered, past which a watch waits on an event a background command carries better.
const MAX: usize = 4; // limit(fact): two hours of empty 30 minute expiries
/// Wakes are a few dozen lines each; this many from the end always holds 2 x the limit of them.
const TAIL_LINES: usize = 4000; // mechanism: a read size that holds the count, no operator choice
/// The last wake is this close to the end: a tail with no expiry skips the full count.
const RECENT_LINES: usize = 200; // mechanism: a read size, the cheap first look
/// What an empty expiry's notice says, up to the duration.
const EXPIRED: &str = "Monitor expired after";

pub fn main() -> i32 {
    if std::env::var("CLAUDE_CODE_SESSION_ATTENDED").as_deref() != Ok("1") {
        return 0;
    }
    let mut payload = String::new();
    if !std::io::stdin().is_terminal() {
        let _ = std::io::stdin().read_to_string(&mut payload);
    }
    let Some(p) = json::parse(&payload).filter(|p| !p.at("stop_hook_active").truthy()) else {
        return 0;
    };
    let (sid, transcript) = (
        p.str_at("session_id"),
        Path::new(p.str_at("transcript_path")),
    );
    if matches!(sid, "" | "." | "..") || sid.contains('/') || !transcript.is_file() {
        return 0;
    }
    let Ok(conf) = Conf::load() else { return 0 };
    let state = agent_core::paths::state_dir("EMPTY_WAKE_STATE", "empty-wakes");
    let run = Run {
        ledger: conf.ledger(),
        live: &|| Live::read(&conf.panel),
        state,
        max: MAX,
        notify,
    };
    if let Some(block) = run.check(sid, transcript, p.str_at("cwd")) {
        fleet_base::call::emit(block);
    }
    0
}

/// `agent-notify -p high`; false when it is not installed.
fn notify(title: &str, body: &str) -> bool {
    fleet_base::status(
        Command::new("agent-notify")
            .args(["-p", "high", "-t", title, body])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    )
    .is_ok()
}

/// One Stop's check: where the labels and markers live and who pages.
struct Run<'a> {
    ledger: Ledger<'a>,
    /// The live sessions a label change resolves against, read only when one is made.
    live: &'a dyn Fn() -> Live,
    state: PathBuf,
    max: usize,
    notify: fn(&str, &str) -> bool,
}

impl Run<'_> {
    fn has(&self, sid: &str, label: &str) -> bool {
        self.ledger.labels_of(sid).split(',').any(|l| l == label)
    }

    fn label(&self, sid: &str, op: &str) {
        let _ = self.ledger.label(sid, &[op.to_string()], &(self.live)());
    }

    /// The block line to print, None to let the turn end; the label and markers updated either way.
    fn check(&self, sid: &str, transcript: &Path, cwd: &str) -> Option<String> {
        let paged = self.state.join(format!("{sid}.paged"));
        // Set on this run's first block: a page means a block was given and the session kept spinning.
        let blocked = self.state.join(format!("{sid}.blocked"));
        let spinning = self.has(sid, "spinning");
        // The short read first: with no expiry near the end, the long one is not made.
        let recent = tail_lines(transcript, RECENT_LINES)
            .iter()
            .any(|l| l.contains(EXPIRED));
        let n = match recent {
            true => run_length(&tail_lines(transcript, TAIL_LINES)),
            false => 0,
        };
        if n < self.max {
            if spinning {
                self.label(sid, "-spinning");
            }
            let _ = (fs::remove_file(&paged), fs::remove_file(&blocked));
            return None;
        }
        if !spinning {
            self.label(sid, "+spinning");
        }
        if n >= self.max * 2 && blocked.exists() && !paged.exists() {
            let base = Path::new(cwd)
                .file_name()
                .map_or(String::new(), |b| b.to_string_lossy().into_owned());
            let short: String = sid.chars().take(8).collect();
            let body = format!(
                "Session {short} ({base}) woke {n} times in a row on a watch that delivered nothing and keeps re-arming it. Close it or tell it what it waits for."
            );
            if (self.notify)("Session spinning on empty watches", &body) {
                let _ = fs::create_dir_all(&self.state).map(|()| agent_core::files::touch(&paged));
            }
        }
        let coord = self.has(sid, "coordinator");
        let _ = fs::create_dir_all(&self.state).map(|()| agent_core::files::touch(&blocked));
        let coord_arm = match coord {
            true => {
                "A coordinator waits with Bash run_in_background on `coord-watch --until <plan>` (coordinate step 3): it wakes you once, on an event, with no expiry. "
            }
            false => "",
        };
        let reason = format!(
            "empty-wakes: this is wake {n} in a row on a Monitor expiry with no events since the last real prompt, so the watch is only a timer that re-reads the whole context every 30 minutes. \
             Stop it (TaskStop) and do not re-arm. {coord_arm}\
             Waiting on the human: the pending ask carries the answer (agent-ask reopen-on-answer <id> if the window may close). \
             Waiting on a run or a PR: a background Bash command that exits on its end wakes you once, with no expiry. Then end the turn with no message."
        );
        // gate: hook-stop-empty-wakes
        Some(
            Value::obj(vec![
                ("decision", Value::Str("block".into())),
                ("reason", Value::Str(reason)),
            ])
            .to_pretty(),
        )
    }
}

/// The last `n` lines of the file, read back from its end in blocks, so a transcript of hundreds
/// of MB costs its tail only.
fn tail_lines(path: &Path, n: usize) -> Vec<String> {
    const BLOCK: u64 = 1 << 20; // mechanism: read size, not a limit
    let Ok(mut f) = fs::File::open(path) else {
        return Vec::new();
    };
    let len = f.metadata().map_or(0, |m| m.len());
    let mut start = len;
    // Blocks newest first, each counted once as it is read; joined once at the end.
    let (mut blocks, mut newlines) = (Vec::<Vec<u8>>::new(), 0);
    while start > 0 && newlines <= n {
        let from = start.saturating_sub(BLOCK);
        let mut chunk = vec![0; (start - from) as usize];
        if f.seek(SeekFrom::Start(from))
            .and_then(|_| f.read_exact(&mut chunk))
            .is_err()
        {
            return Vec::new();
        }
        newlines += chunk.iter().filter(|b| **b == b'\n').count();
        blocks.push(chunk);
        start = from;
    }
    let buf: Vec<u8> = blocks.into_iter().rev().flatten().collect();
    let text = String::from_utf8_lossy(&buf);
    let lines: Vec<&str> = text.lines().collect();
    let skip = lines.len().saturating_sub(n);
    lines[skip..].iter().map(|l| l.to_string()).collect()
}

/// Whether a line is an empty expiry wake (Some(true)), a real prompt (Some(false)) or neither.
fn wake_kind(line: &str) -> Option<bool> {
    let v = json::parse(line)?;
    let flag = |k: &str| v.at(k).truthy();
    if v.str_at("type") != "user" || flag("isSidechain") || flag("isMeta") {
        return None;
    }
    let t = match v.dig(&["message", "content"]) {
        Value::Str(s) => s.clone(),
        Value::Arr(a) if a.iter().any(|b| b.str_at("type") == "tool_result") => return None,
        Value::Arr(a) => a
            .iter()
            .map(|b| match b.at("text") {
                Value::Null | Value::Bool(false) => String::new(),
                x => x.text(),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => return None,
    };
    if t.contains("<task-notification>") && empty_expiry(&t) {
        return Some(true);
    }
    let quiet = flag("isCompactSummary")
        || t.starts_with("Base directory for this skill")
        || t.strip_prefix('\n').unwrap_or(&t).starts_with("Stop hook")
        || without_reminders(&t).trim().is_empty();
    (!quiet).then_some(false)
}

/// `Monitor expired after [^\]]* with no events`: some notice whose text before the next `]` says
/// no events came.
fn empty_expiry(t: &str) -> bool {
    t.match_indices(EXPIRED).any(|(i, m)| {
        let rest = &t[i + m.len()..];
        rest.starts_with(' ')
            && rest[..rest.find(']').unwrap_or(rest.len())].contains(" with no events")
    })
}

/// The text with each `<system-reminder>...</system-reminder>` span removed (shortest match).
fn without_reminders(t: &str) -> String {
    const OPEN: &str = "<system-reminder>";
    const CLOSE: &str = "</system-reminder>";
    let (mut out, mut rest) = (String::new(), t);
    while let Some(i) = rest.find(OPEN) {
        let Some(j) = rest[i..].find(CLOSE) else {
            break;
        };
        out.push_str(&rest[..i]);
        rest = &rest[i + j + CLOSE.len()..];
    }
    out + rest
}

/// The empty expiry wakes after the last real prompt: a real prompt resets the count, anything
/// else counted after it adds one.
fn run_length(tail: &[String]) -> usize {
    tail.iter()
        .filter(|l| l.contains("\"type\":\"user\""))
        .filter_map(|l| wake_kind(l))
        .fold(0, |n, empty| if empty { n + 1 } else { 0 })
}

#[cfg(test)]
#[path = "empty_wakes_tests.rs"]
mod tests;
