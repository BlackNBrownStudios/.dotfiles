//! `machine-mode`: how much of this workstation background work may use (`usage.txt`; usage and
//! troubleshooting: `.local/src/docs/machine-mode.md`). The tables, the state file and the clock
//! hours are [`agent_core::machine_mode`]'s; this is the one writer of the mode.
//!
//! The clock hours name the day's parts. When a part begins, `clock` switches to its mode, except
//! that a mode set by hand holds while the human is here (fleet-presence): the tick then exits 75
//! and machine-clock.service retries it every 15 minutes, so the part's mode applies at the first
//! retry after they are away. Inside a part nothing else runs, so a hand switch stands until the
//! next part begins.
//!
//! A mode sets one thing, its level: how fast the fleet starts work. fleet-dispatch and claude-acct
//! room scale their limits by it where they read them, so a switch writes only the state file. No
//! mode stops dispatch: `agent-hold set dispatch` is the one full stop. The status shows a dispatch
//! hold by anyone, and never sets or lifts one.

use crate::json::Value;
use agent_core::machine_mode as mm;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const USAGE: &str = include_str!("usage.txt");

/// The tick's exit when a hand mode holds while the human is here: machine-clock.service retries it.
const HELD: i32 = crate::EX_TEMPFAIL; // mechanism: the status machine-clock.service restarts on
/// The tick's exit when the hours cannot place now: the one status the unit does not retry.
const NO_PART: i32 = 2; // mechanism: machine-clock.service's RestartPreventExitStatus

struct Mm {
    state: PathBuf,
    /// The state before the last hand switch (PREV: lines) and what that switch wrote (NOW: lines).
    undo: PathBuf,
    modes: String,
    modes_name: String,
    hours: String,
    hours_name: String,
}

fn die(msg: &str) -> i32 {
    eprintln!("machine-mode: {msg}");
    1
}

fn read(p: &PathBuf) -> Option<String> {
    std::fs::read_to_string(p).ok()
}

/// `text`'s lines, each behind PREFIX.
fn prefixed(text: &str, prefix: &str) -> Vec<String> {
    text.lines().map(|l| format!("{prefix}{l}")).collect()
}

pub fn run(args: &[String]) -> i32 {
    let m = Mm::new();
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a.first().copied() {
        None | Some("") => m.status(),
        Some("hours") => m.list_hours(),
        Some("--json") => m.json(),
        Some("-h" | "--help") => {
            print!("{USAGE}");
            0
        }
        Some("next") => m.switch(&m.next(), "hand", None, true),
        Some("clock") => m.clock(),
        Some("undo") => m.undo_switch(a.get(1).copied().unwrap_or("")),
        Some("auto") => match m.target() {
            Ok((part, want)) => m.switch(&want, "clock", Some(&part), true),
            Err(e) => die(&e),
        },
        Some(mode) if m.is_mode(mode) => m.switch(mode, "hand", None, true),
        Some(x) => die(&format!("no mode '{x}' (modes: {})", m.names().join(" "))),
    }
}

impl Mm {
    fn new() -> Mm {
        let state = mm::state_file();
        let undo = agent_core::files::with_suffix(&state, ".undo");
        let (modes, modes_name) = mm::modes();
        let (hours, hours_name) = mm::hours();
        Mm {
            state,
            undo,
            modes,
            modes_name,
            hours,
            hours_name,
        }
    }

    fn state_text(&self) -> String {
        read(&self.state).unwrap_or_default()
    }

    fn value(&self, name: &str) -> String {
        mm::state_value(&self.state_text(), name)
    }

    fn names(&self) -> Vec<&str> {
        mm::rows(&self.modes)
            .map(|r| r.split('|').next().unwrap_or(""))
            .collect()
    }

    fn is_mode(&self, m: &str) -> bool {
        self.names().contains(&m)
    }

    fn current(&self) -> String {
        mm::mode_of(&self.modes, &self.value("MACHINE_MODE"))
    }

    fn level(&self) -> String {
        mm::level_of(&self.modes, &self.value("MACHINE_MODE"))
    }

    /// Who set the mode in force: the state's MODE_BY, and hand for a state file from before the
    /// clock, which names no setter.
    fn by(&self) -> String {
        let by = self.value("MODE_BY");
        if by.is_empty() && !self.value("MACHINE_MODE").is_empty() {
            return "hand".into();
        }
        by
    }

    /// The hours row now (MACHINE_MODE_NOW, else the local clock) as part, window, mode, for.
    fn part(&self) -> Option<[&str; 4]> {
        let now = crate::env_set("MACHINE_MODE_NOW")
            .unwrap_or_else(|| crate::clock::local_clock(crate::clock::now_f64() as i64));
        let row = mm::clock_part(&self.hours, &now)?;
        let mut f = row.splitn(4, '|');
        Some([(); 4].map(|()| f.next().unwrap_or("")))
    }

    fn next(&self) -> String {
        let names = self.names();
        let cur = self.current();
        let at = names.iter().position(|n| *n == cur);
        at.and_then(|i| names.get(i + 1))
            .or(names.first())
            .map_or_else(String::new, |s| s.to_string())
    }

    /// Who holds dispatch, empty when nobody does.
    fn dispatch_holder() -> String {
        let (_, out) = crate::code_and_out(Command::new("agent-hold").arg("list"));
        let held: Vec<&str> = out
            .lines()
            .filter(|l| crate::field(l, 0) == "dispatch")
            .map(|l| crate::field(l, 2))
            .collect();
        held.join("\n")
    }

    fn status(&self) -> i32 {
        println!("mode: {}", self.current());
        println!("level: {}", self.level());
        match Self::dispatch_holder() {
            by if by.is_empty() => println!("new agent sessions: as today"),
            by => println!("new agent sessions: paused by {by}"),
        }
        match self.part() {
            None => println!("clock: no part of {} holds the time now", self.hours_name),
            Some([part, window, want, _]) => {
                let by = if self.value("MODE_BY") == "hand" { "by hand" } else { "by the clock" };
                println!("clock: {part} ({window}) runs {want}; this mode was set {by}");
            }
        }
        0
    }

    fn list_hours(&self) -> i32 {
        let now = self.part().map(|p| p[0].to_string());
        for r in mm::rows(&self.hours) {
            let mut f = r.splitn(4, '|');
            let [part, window, mode, why] = [(); 4].map(|()| f.next().unwrap_or(""));
            let mark = if now.as_deref() == Some(part) { "  <- now" } else { "" };
            println!("{part:<8} {window:<12} {mode:<9} {why}{mark}");
        }
        0
    }

    /// The id of the hand switch `undo` can take back now, empty when none can.
    fn undo_at(&self) -> String {
        let Some(u) = read(&self.undo) else {
            return String::new();
        };
        if !self.undo_matches(&u) {
            return String::new();
        }
        u.lines()
            .filter_map(|l| l.strip_prefix("AT:"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The state is still what the recorded switch wrote.
    fn undo_matches(&self, undo: &str) -> bool {
        let now: Vec<String> = undo.lines().filter(|l| l.starts_with("NOW:")).map(String::from).collect();
        prefixed(&self.state_text(), "NOW:") == now
    }

    fn json(&self) -> i32 {
        let by = self.by();
        let [part, window, want, _] = self.part().unwrap_or([""; 4]);
        let s = |v: &str| Value::Str(v.to_string());
        let modes = mm::rows(&self.modes)
            .map(|r| {
                let mut f = r.split('|');
                let name = f.next().unwrap_or("");
                let level = f.next().map_or(Value::Null, s);
                Value::obj(vec![("name", s(name)), ("level", level)])
            })
            .collect();
        let doc = Value::obj(vec![
            ("mode", s(&self.current())),
            ("level", s(&self.level())),
            ("by", s(if by.is_empty() { "clock" } else { &by })),
            ("part", s(part)),
            ("window", s(window)),
            ("clock_mode", s(want)),
            ("dispatch_held_by", s(&Self::dispatch_holder())),
            ("undo_at", s(&self.undo_at())),
            ("modes", Value::Arr(modes)),
        ]);
        println!("{}", doc.to_pretty());
        0
    }

    /// The part now and the mode it runs; Err says why there is none.
    fn target(&self) -> Result<(String, String), String> {
        let Some([part, _, want, _]) = self.part() else {
            return Err(format!("no part of {} holds the time now", self.hours_name));
        };
        if !self.is_mode(want) {
            return Err(format!(
                "the {part} part names mode '{want}', which is not in {}",
                self.modes_name
            ));
        }
        Ok((part.into(), want.into()))
    }

    /// The timer's tick: 0 done or nothing to do; 75 a hand mode held while the human is here; 1 a
    /// state file that could not be written; 2 an hours file that cannot place now. The unit
    /// retries 75 and 1 every 15 minutes and never 2.
    fn clock(&self) -> i32 {
        let (part, want) = match self.target() {
            Ok(t) => t,
            Err(e) => {
                die(&e);
                return NO_PART;
            }
        };
        if self.value("CLOCK_PART") == part {
            return 0; // applied this part already
        }
        let cur = self.current();
        if self.by() == "hand" && cur != want && human_here() {
            println!("machine-mode: {part} began; {cur} was set by hand and you are here, so it holds until you are away (machine-mode auto hands it back)");
            return HELD;
        }
        self.switch(&want, "clock", Some(&part), false)
    }

    /// Apply a mode. A hand switch records the part it was made in, so the clock leaves it until the
    /// next part begins; one with `undo` keeps the state before it for `undo`.
    fn switch(&self, mode: &str, by: &str, part: Option<&str>, undo: bool) -> i32 {
        let part = part.map_or_else(|| self.part().map_or("", |p| p[0]).to_string(), String::from);
        let before = self.state_text();
        let text = format!("MACHINE_MODE={mode}\nMODE_BY={by}\nCLOCK_PART={part}\n");
        if self.write_state(&text).is_err() {
            return die(&format!("could not write {}", self.state.display()));
        }
        if undo {
            self.record_undo(&before);
        }
        signal();
        self.status()
    }

    fn write_state(&self, text: &str) -> std::io::Result<()> {
        if let Some(d) = self.state.parent() {
            std::fs::create_dir_all(d)?;
        }
        replace(&self.state, text)
    }

    /// Keep the state before a switch, with what the switch just wrote, for `undo`.
    fn record_undo(&self, before: &str) {
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let mut lines = vec![format!("AT:{at}")];
        lines.extend(prefixed(before.trim_end_matches('\n'), "PREV:"));
        lines.extend(prefixed(&self.state_text(), "NOW:"));
        let _ = replace(&self.undo, &(lines.join("\n") + "\n"));
    }

    /// Restore the state before the last hand switch. Refused once the state is not the one that
    /// switch wrote (the clock moved it, or another switch did), so an old Undo never reverts a
    /// newer change; and an Undo shown for an older switch (AT) never takes back a newer one.
    fn undo_switch(&self, at: &str) -> i32 {
        let Some(u) = read(&self.undo) else {
            return die("nothing to undo");
        };
        if !self.undo_matches(&u) {
            let _ = std::fs::remove_file(&self.undo);
            return die("the mode changed since that switch: nothing to undo");
        }
        let recorded: Vec<&str> = u.lines().filter_map(|l| l.strip_prefix("AT:")).collect();
        if !at.is_empty() && at != recorded.join("\n") {
            return die("a newer switch was made since: nothing to undo");
        }
        let prev: Vec<&str> = u.lines().filter_map(|l| l.strip_prefix("PREV:")).collect();
        let _ = std::fs::remove_file(&self.undo);
        if prev.is_empty() {
            let _ = std::fs::remove_file(&self.state);
        } else if replace(&self.state, &(prev.join("\n") + "\n")).is_err() {
            return die(&format!("could not write {}", self.state.display()));
        }
        signal();
        self.status()
    }
}

/// FILE replaced whole by TEXT through a temp file beside it.
fn replace(file: &PathBuf, text: &str) -> std::io::Result<()> {
    let tmp = agent_core::files::with_suffix(file, &format!(".{}", std::process::id()));
    std::fs::write(&tmp, text)
        .and_then(|()| std::fs::rename(&tmp, file))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
}

/// True unless fleet-presence says away. Unreadable counts as here: the slower rate.
fn human_here() -> bool {
    let (_, out) = crate::code_and_out(Command::new("fleet-presence").stderr(Stdio::null()));
    !out.starts_with("away")
}

/// Tell the bar the mode changed; a desk that is not there changes nothing.
fn signal() {
    let desk = agent_core::session::home().join(".local/bin/desk");
    let _ = crate::status(
        Command::new(desk)
            .args(["signal", "custom/machine-mode"])
            .stderr(Stdio::null()),
    );
}

#[cfg(test)]
mod tests {
    use super::prefixed;

    #[test]
    fn each_line_takes_its_prefix() {
        assert_eq!(prefixed("A=1\nB=2\n", "NOW:"), ["NOW:A=1", "NOW:B=2"]);
        assert!(prefixed("", "PREV:").is_empty());
    }
}
