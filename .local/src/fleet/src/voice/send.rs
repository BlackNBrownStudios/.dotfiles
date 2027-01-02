//! `agent-voice send`: a take typed into one live pane through `agent-panel send`, behind the
//! one-pane guard, or queued and started as a new session. What it says is kept, in order, so the
//! picker can show it as a toast once its window is gone.

use fleet_base::json::{self, Value};
use std::io::Write;
use std::process::{Command, Stdio};

/// What a send said and its exit: each line to stderr (`true`) or stdout.
#[derive(Default)]
pub struct Said {
    pub rc: i32,
    pub lines: Vec<(bool, String)>,
}

impl Said {
    fn out(&mut self, s: &str) {
        self.text(false, s);
    }

    fn err(&mut self, s: &str) {
        self.text(true, s);
    }

    fn text(&mut self, err: bool, s: &str) {
        self.lines.extend(s.lines().map(|l| (err, l.to_string())));
    }

    /// End with `rc`, saying `msg` (prefixed with the tool's name) on stderr.
    fn fail(mut self, rc: i32, msg: &str) -> Said {
        self.err(&format!("agent-voice: {msg}"));
        self.rc = rc;
        self
    }

    /// Every line, as `2>&1` captures them.
    pub fn joined(&self) -> String {
        self.lines
            .iter()
            .map(|(_, l)| l.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Print each line to its stream and give the exit code.
    pub fn print(&self) -> i32 {
        for (err, l) in &self.lines {
            if *err {
                eprintln!("{l}");
            } else {
                println!("{l}");
            }
        }
        self.rc
    }
}

/// Run `cmd` with `stdin` on its stdin, its stdout and stderr kept: (exit, stdout, stderr), 127
/// for one that could not start.
fn run(cmd: &mut Command, stdin: Option<&str>) -> (i32, String, String) {
    cmd.stdin(if stdin.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let Ok(mut child) = fleet_base::spawn(cmd) else {
        return (127, String::new(), String::new());
    };
    if let (Some(text), Some(mut w)) = (stdin, child.stdin.take()) {
        let _ = w.write_all(text.as_bytes());
    }
    match child.wait_with_output() {
        Ok(o) => (
            fleet_base::rc_of(o.status),
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        ),
        Err(_) => (127, String::new(), String::new()),
    }
}

/// The `agent-panel list --json` rows; a read with a gap (exit 3) still gives the agents it saw.
pub fn panel_rows() -> Vec<Value> {
    match fleet_base::code_and_out(Command::new("agent-panel").args(["list", "--json"])) {
        (0 | 3, out) => json::values(&out),
        _ => Vec::new(),
    }
}

/// Send `text` to `to`: `tmux:<server>/<session>:<window>`, `pane:<server>/<pane>` or `new:<project>`.
pub fn send(to: &str, text: &str) -> Said {
    let said = Said::default();
    if text.trim().is_empty() {
        return said.fail(1, "send: no text");
    }
    let key = match to.split_once(':') {
        Some(("new", p)) if !p.is_empty() => return new_session(said, p, text),
        Some(("tmux", t)) if !t.is_empty() => "target",
        Some(("pane", t)) if !t.is_empty() => "pane",
        _ => {
            return said.fail(
                1,
                &format!("send: unknown target '{to}' (tmux:, pane: or new:)"),
            )
        }
    };
    let want = &to[to.find(':').map_or(0, |i| i + 1)..];
    let rows: Vec<Value> = panel_rows()
        .into_iter()
        .filter(|r| r.at(key).as_str() == Some(want))
        .collect();
    match crate::pane_guard::one_pane(want, &rows) {
        Ok(pane) => type_into(said, &pane, text),
        Err((why, list)) => {
            let mut s = said.fail(2, &why);
            s.out(&list);
            s
        }
    }
}

/// `agent-panel send` of `text` into `pane`.
fn type_into(mut said: Said, pane: &str, text: &str) -> Said {
    let (rc, out, err) = run(
        Command::new("agent-panel").args(["send", "--pane", pane, text]),
        None,
    );
    said.out(&out);
    said.err(&err);
    match rc {
        0 => {
            said.out(&format!("sent to {pane}"));
            said
        }
        3 => said.fail(
            3,
            &format!("the text is in {pane}'s input box; press Enter there"),
        ),
        _ => said.fail(1, &format!("send: agent-panel send failed ({rc})")),
    }
}

/// Queue `text` as a want for `project`, then start that item; exit 4 when it waits (on a board
/// row the queue sent it to, or for a dispatch pass to start it).
fn new_session(mut said: Said, project: &str, text: &str) -> Said {
    let mut add = Command::new("agent-queue");
    add.args([
        "add",
        "--project",
        project,
        "--from",
        "human",
        "--want",
        "voice",
    ]);
    let (rc, out, err) = run(&mut add, Some(&format!("{text}\n")));
    said.err(&err);
    if rc == 5 {
        return said.fail(4, &format!("your words are on a board row for {project}, which dispatch promotes and starts as slots open"));
    }
    if rc != 0 {
        return said.fail(1, &format!("send: agent-queue add failed for {project}"));
    }
    let Some(slug) = out.lines().next().and_then(|l| l.split_whitespace().nth(1)) else {
        return said.fail(
            1,
            &format!(
                "send: agent-queue add printed no item: {}",
                out.trim_end_matches('\n')
            ),
        );
    };
    let (rc, o, e) = run(
        Command::new("fleet-dispatch").args(["start", "--item", slug]),
        None,
    );
    said.err(&o);
    said.err(&e);
    if rc == 0 {
        return said;
    }
    said.fail(
        4,
        &format!("queued {slug}, but it did not start; a dispatch pass starts it"),
    )
}
