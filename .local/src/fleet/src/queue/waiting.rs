//! The rows held in each sheet's `## Waiting` (plan ar-10439 P2). `release-waiting` moves each open
//! Waiting row whose gates all read clear, by the gate verb's own evaluation, to the top of its sheet's
//! Tasks through `notes ptask release`; `held-tasks` checks that no open Tasks row, a later release's
//! included, waits on an `after/`, `at/` or `ask/` gate. Both say so when the board cannot be read, and
//! neither reads a held queue item: that is `dispatch-held`'s.

use super::board::{self, Row};
use super::gate::{Line, Taken};
use super::hold::World;
use std::process::{Command, Stdio};

/// What an op printed and its exit.
#[derive(Debug, Default, PartialEq)]
pub struct Said {
    pub out: Vec<String>,
    pub err: Vec<String>,
    pub rc: i32,
}

/// The exit of a board or gate that could not be read.
pub const EX_UNREAD: i32 = 2; // mechanism: an exit contract, as gate and dispatch-held read it

/// The gate families a row waits in Waiting for, which no open Tasks row may carry unclear.
pub(crate) const WAITING_GATES: [&str; 3] = ["after/", "at/", "ask/"];

pub(crate) fn waiting_gate(t: &str) -> bool {
    WAITING_GATES.iter().any(|p| t.starts_with(p))
}

fn id(r: &Row) -> Option<&str> {
    r.id.as_deref().filter(|i| !i.is_empty())
}

/// `<tag> <state>: <why>` for each line, joined by `; `.
fn gates(lines: &[Line]) -> String {
    lines
        .iter()
        .map(|l| format!("#{} {}: {}", l.tag, l.state.word(), l.why))
        .collect::<Vec<_>>()
        .join("; ")
}

/// `notes [--profile P] ptask <project> [--owner agent] release <id>`: none when it moved the row or
/// found it on the board already, else what notes said.
fn notes_release(notes: &str, r: &Row, id: &str) -> Option<String> {
    let mut c = Command::new(notes);
    if !r.profile.is_empty() {
        c.args(["--profile", &r.profile]);
    }
    c.args(["ptask", &r.project]);
    if r.owner.is_empty() || r.owner == "agent" {
        c.args(["--owner", "agent"]);
    }
    c.args(["release", id]).stdin(Stdio::null());
    match fleet_base::output(&mut c) {
        Ok(o) if o.status.success() => None,
        Ok(o) => Some(
            String::from_utf8_lossy(&o.stderr)
                .lines()
                .next()
                .unwrap_or("notes failed")
                .to_string(),
        ),
        Err(e) => Some(e.to_string()),
    }
}

/// `release-waiting [--dry-run]` over notes at `notes`, its `after/` rows in `states` when a test
/// seeds them. Each open Waiting row whose every gate clears is released once; a held row stays and
/// prints nothing but under `--dry-run`. Exit 1 when a release failed, 2 when the board is unread.
pub fn release(w: &World, notes: &str, states: &[(&str, &str)], dry: bool) -> Said {
    let mut s = Said::default();
    let Some(b) = board::read_with(notes, "", &[], &["--waiting"]) else {
        s.err
            .push("release-waiting: unreadable: notes board --json --waiting failed".into());
        s.rc = EX_UNREAD;
        return s;
    };
    let rows: Vec<&Row> = b.waiting.iter().filter(|r| r.open()).collect();
    let mut t = Taken::of_rows(w, &rows, states);
    for r in rows {
        let Some(id) = id(r) else { continue };
        let Some(held) = t.held(id, &|_| false) else {
            continue;
        };
        let p = &r.project;
        if !held.is_empty() {
            if dry {
                s.out.push(format!("held {p} {id}: {}", gates(&held)));
            }
            continue;
        }
        if dry {
            s.out
                .push(format!("would release {p} {id}: its gates cleared"));
            continue;
        }
        match notes_release(notes, r, id) {
            None => s.out.push(format!("released {p} {id}: its gates cleared")),
            Some(why) => {
                s.err
                    .push(format!("release-waiting: {p} {id} stays in Waiting: {why}"));
                s.rc = 1;
            }
        }
    }
    s
}

/// `held-tasks`: each open Tasks row (a later release's too) whose `after/`, `at/` or `ask/` gate is
/// not clear, exit 1; none, exit 0 with the count read; a board or `after/` row that cannot be read,
/// exit 2. A started row is in flight, so its gates are past.
pub fn held_tasks(w: &World, notes: &str, states: &[(&str, &str)]) -> Said {
    let mut s = Said::default();
    let unread = |s: &mut Said, what: &str| {
        s.err.push(format!("held-tasks: unreadable: {what}"));
        s.rc = EX_UNREAD;
    };
    let Some(b) = board::read_with(notes, "", &[], &["--later"]) else {
        unread(&mut s, "notes board --json --later failed");
        return s;
    };
    let rows: Vec<&Row> = b
        .rows
        .iter()
        .chain(&b.later)
        .filter(|r| r.state == "open" && r.tags.iter().any(|t| waiting_gate(t)))
        .collect();
    let mut t = Taken::of_rows(w, &rows, states);
    if t.unread() {
        unread(
            &mut s,
            "an after/ row's state (notes board --json --id failed)",
        );
        return s;
    }
    for r in &rows {
        let Some(id) = id(r) else { continue };
        let held = t.held(id, &|g| !waiting_gate(g)).unwrap_or_default();
        for l in held {
            let (p, st) = (&r.project, l.state.word());
            let why = format!("{p} {id}: a Tasks row held by #{} ({st}): {}", l.tag, l.why);
            s.out.push(why);
            s.rc = 1;
        }
    }
    if s.rc == 0 {
        let n = b.rows.len() + b.later.len();
        s.out.push(format!(
            "held-tasks: no Tasks row waits on an after, at or ask gate (rows read: {n})"
        ));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::writers::fixture::{script, world};
    use fleet_base::test_util::{write, Scratch};
    use std::path::Path;

    /// A notes that prints `board.json` for `board` and logs each other call's arguments.
    fn notes(s: &Scratch, board: &str) -> String {
        let d = &s.0;
        write(&d.join("board.json"), board);
        let body = format!(
            r#"d={d}
case " $* " in *" board "*) [ -f $d/board.fail ] && exit 1; cat $d/board.json;; *) echo "$*" >> $d/calls; if [ -f $d/release.fail ]; then echo "no such row" >&2; exit 1; fi;; esac"#,
            d = d.display()
        );
        script(&d.join("bin/notes"), &body)
    }

    fn calls(s: &Scratch) -> Vec<String> {
        std::fs::read_to_string(s.0.join("calls"))
            .unwrap_or_default()
            .lines()
            .map(String::from)
            .collect()
    }

    fn row(id: &str, tags: &[&str]) -> String {
        let tags: Vec<String> = tags.iter().map(|t| format!("\"{t}\"")).collect();
        format!(
            r#"{{"id":"{id}","state":"open","project":"p","owner":"agent","profile":"","tags":[{}]}}"#,
            tags.join(",")
        )
    }

    fn ask(asks: &Path, id: &str, status: &str) {
        write(
            &asks.join(format!("p/{id}.md")),
            &format!("status: {status}\n"),
        );
    }

    // The fixture's clock reads 2026-12-08T12:00.
    #[test]
    fn a_waiting_row_releases_once_only_when_every_gate_clears() {
        let s = Scratch::new("waiting-release");
        let w = world(&s);
        ask(&w.asks, "Aa1", "answered");
        ask(&w.asks, "Bb2", "pending");
        let waiting = [
            row("w-1", &["after/d-1"]),
            row("w-2", &["after/o-1"]),
            row("w-3", &["at/1100"]),
            row("w-4", &["at/1300"]),
            row("w-5", &["ask/Aa1"]),
            row("w-6", &["ask/Bb2"]),
            row("w-7", &["after/d-1", "at/1100", "ask/Aa1"]),
            row("w-8", &["after/d-1", "at/1100", "ask/Bb2"]),
            row("w-9", &["after/o-1", "at/1100", "ask/Aa1"]),
        ];
        let json = format!(r#"{{"rows":[],"waiting":[{}]}}"#, waiting.join(","));
        let n = notes(&s, &json);
        let states = [("d-1", "done"), ("o-1", "open")];

        let dry = release(&w, &n, &states, true);
        assert!(calls(&s).is_empty(), "a dry run releases nothing");
        assert!(dry
            .out
            .contains(&"would release p w-7: its gates cleared".to_string()));
        let held = dry
            .out
            .iter()
            .find(|l| l.starts_with("held p w-8"))
            .unwrap();
        assert!(held.contains("#ask/Bb2 pending"), "{held}");

        let got = release(&w, &n, &states, false);
        assert_eq!(got.rc, 0, "{got:?}");
        let released = ["w-1", "w-3", "w-5", "w-7"];
        let want: Vec<String> = released
            .iter()
            .map(|i| format!("released p {i}: its gates cleared"))
            .collect();
        assert_eq!(got.out, want);
        let want: Vec<String> = released
            .iter()
            .map(|i| format!("ptask p --owner agent release {i}"))
            .collect();
        assert_eq!(calls(&s), want, "one release call per cleared row");
    }

    #[test]
    fn an_unread_board_or_a_failed_release_says_so_and_moves_nothing_else() {
        let s = Scratch::new("waiting-unread");
        let w = world(&s);
        let json = format!(
            r#"{{"rows":[],"waiting":[{},{}]}}"#,
            row("w-1", &["at/1100"]),
            row("w-2", &["at/1300"])
        );
        let n = notes(&s, &json);
        write(&s.0.join("board.fail"), "");
        let got = release(&w, &n, &[], false);
        assert_eq!(got.rc, EX_UNREAD);
        assert!(got.err[0].contains("unreadable"), "{got:?}");
        assert!(calls(&s).is_empty());

        std::fs::remove_file(s.0.join("board.fail")).unwrap();
        write(&s.0.join("release.fail"), "");
        let got = release(&w, &n, &[], false);
        assert_eq!(got.rc, 1);
        assert_eq!(
            got.err,
            ["release-waiting: p w-1 stays in Waiting: no such row"]
        );
        assert_eq!(calls(&s).len(), 1, "the held row was not tried");
    }

    #[test]
    fn a_held_tasks_row_fails_the_check_and_names_its_gate() {
        let s = Scratch::new("held-tasks");
        let w = world(&s);
        ask(&w.asks, "Bb2", "pending");
        let started = row("t-4", &["after/o-1"]).replace("\"open\"", "\"doing\"");
        let json = format!(
            r#"{{"rows":[{},{},{},{started}],"later":[{}]}}"#,
            row("t-1", &["after/d-1", "at/1100", "hold/x"]),
            row("t-2", &["size/s"]),
            row("t-3", &["ask/Bb2"]),
            row("l-1", &["at/1300"])
        );
        let n = notes(&s, &json);
        let states = [("d-1", "done"), ("o-1", "open")];
        let got = held_tasks(&w, &n, &states);
        assert_eq!(got.rc, 1, "{got:?}");
        assert_eq!(got.out.len(), 2, "{got:?}");
        assert!(
            got.out[0].starts_with("p t-3: a Tasks row held by #ask/Bb2 (pending)"),
            "{got:?}"
        );
        assert!(
            got.out[1].starts_with("p l-1: a Tasks row held by #at/1300 (pending)"),
            "a later release's row is read: {got:?}"
        );

        // Cleared gates pass; the negative control above is the same reader.
        let json = format!(
            r#"{{"rows":[{}],"later":[]}}"#,
            row("t-1", &["after/d-1", "at/1100"])
        );
        let n = notes(&s, &json);
        let got = held_tasks(&w, &n, &states);
        assert_eq!(got.rc, 0, "{got:?}");
        assert_eq!(
            got.out,
            ["held-tasks: no Tasks row waits on an after, at or ask gate (rows read: 1)"]
        );

        write(&s.0.join("board.fail"), "");
        assert_eq!(held_tasks(&w, &n, &states).rc, EX_UNREAD);
    }
}
