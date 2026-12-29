//! agent-ask's side of the queue's ask port (queue/asktool.rs), connected by bin/agent-queue.rs.
//! `said` and `close` run in process. `post` runs agent-ask's own program, since the ask is filed by no session
//! and posting reads the asker from the environment: the child's has no session, item or window.

use super::relay::human_words;
use crate::queue::asks::is_id;
use crate::queue::asktool::{AskTool, Post};
use crate::store::caller::Caller;
use crate::store::text::oneline;
use fleet_base::clock;
use std::path::Path;
use std::process::{Command, Stdio};

pub const TOOL: AskTool = AskTool { said, post, close };

/// What names the asker in a session's environment.
const ASKER: [&str; 5] = [
    "CLAUDE_CODE_SESSION_ID",
    "AGENT_QUEUE_ITEM",
    "TMUX",
    "TMUX_PANE",
    "AGENTCTL_NAME",
];

fn said(since: i64, quote: &str) -> Result<(), String> {
    let since = clock::utc_z(since);
    human_words(&Caller::load(), &oneline(quote), &since).map(|_| ())
}

/// Close an ask the queue posted once what it asked is settled: in process, stamped by agent-queue,
/// and only while it is still pending (state::cancel_pending), so an answer the human gave wins.
fn close(root: &Path, id: &str, why: &str) -> Result<(), String> {
    super::state::cancel_pending(root, (id, "agent-queue"), &[why.to_string()], clock::now())
        .map(|_| ())
        .map_err(|(_, e)| e)
}

/// agent-ask: `$AGENT_ASK`, else this checkout's.
fn program() -> Result<String, String> {
    match fleet_base::var("AGENT_ASK") {
        a if !a.is_empty() => Ok(a),
        _ => fleet_base::checkout::local()
            .map(|l| l.join("bin/agent-ask").to_string_lossy().into_owned()),
    }
}

fn post(p: &Post) -> Result<String, String> {
    let program = program()?;
    let mut cmd = Command::new(&program);
    cmd.arg("post");
    for (flag, val) in [
        ("--project", p.project),
        ("--kind", p.kind),
        ("--profile", p.profile),
        ("--options", p.options),
        ("--recommend", p.recommend),
        ("--why", p.why),
        ("--context", p.context),
        ("--resume", p.resume),
    ] {
        if !val.is_empty() {
            cmd.args([flag, val]);
        }
    }
    cmd.args(["--", p.question])
        .env("AGENT_ASK_ROOT", p.root)
        .env("PROJECT_MAP_FILE", p.map)
        .stdin(Stdio::null());
    for k in ASKER {
        cmd.env_remove(k);
    }
    let out = fleet_base::output(&mut cmd).map_err(|e| format!("{program}: {e}"))?;
    posted(&out.stdout, &out.stderr)
}

/// What agent-ask post printed: the ask id, its stdout's last line; else the first line of its stderr.
fn posted(stdout: &[u8], stderr: &[u8]) -> Result<String, String> {
    let stdout = String::from_utf8_lossy(stdout);
    let aid = stdout
        .trim_end_matches('\n')
        .rsplit('\n')
        .next()
        .unwrap_or("");
    if is_id(aid) {
        return Ok(aid.to_string());
    }
    Err(String::from_utf8_lossy(stderr)
        .lines()
        .find(|l| !l.is_empty())
        .unwrap_or("")
        .to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posted_reads_the_id_from_the_last_stdout_line_else_the_first_stderr_line() {
        assert_eq!(posted(b"posted\nkxL6vp\n", b""), Ok("kxL6vp".into()));
        assert_eq!(
            posted(b"", b"\nagent-ask: no such project\nmore\n"),
            Err("agent-ask: no such project".into())
        );
    }
}
