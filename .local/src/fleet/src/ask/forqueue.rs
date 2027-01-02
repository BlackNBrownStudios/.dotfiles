//! agent-ask's side of the queue's ask port (queue/asktool.rs), connected by bin/agent-queue.rs.
//! `said` and `close` run in process. `post` runs agent-ask's own program, since the ask is filed by no session
//! and posting reads the asker from the environment: the child's has no session, item or window.

use super::relay::human_words;
use crate::dispatch_constants::map_path;
use crate::queue::asks::{self, is_id};
use crate::queue::asktool::{AskTool, Post};
use crate::queue::story::project_board;
use crate::store::caller::Caller;
use crate::store::text::oneline;
use fleet_base::clock;
use std::path::Path;
use std::process::{Command, Stdio};

pub const TOOL: AskTool = AskTool { said, post, close };

/// What names the asker in a session's environment. The asker is the queue, never the session that
/// ran the verb, so its attended flag goes too: an attended asker would print the card for that
/// session to end its turn on, and post would never route a scope question to a worker (post.rs).
const ASKER: [&str; 6] = [
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_SESSION_ATTENDED",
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
        ("--task", p.task),
        ("--blocker", p.blocker),
        ("--agent", p.agent),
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
    posted(out.status.code().unwrap_or(-1), &out.stdout, &out.stderr)
}

/// What agent-ask post printed: the ask id, its stdout's last line. An action is no decision: post routes it
/// to a human-sheet row or joins one already routed, exit 2 with no id, and names the ask standing for the
/// act as "ask <id> stands for it" (pinned in agent_ask_post.bats); that ask is the id. Why: read as a failed
/// post, a cancelled ask was posed again every pass, 28 holds and sheet rows for 13uTud (ar-5747). Else
/// `exit <code>: ` and the first line of its stderr.
fn posted(code: i32, stdout: &[u8], stderr: &[u8]) -> Result<String, String> {
    let stderr = String::from_utf8_lossy(stderr);
    if code == 2 {
        if let Some(id) = standing(&stderr) {
            return Ok(id.to_string());
        }
    }
    let stdout = String::from_utf8_lossy(stdout);
    let aid = stdout
        .trim_end_matches('\n')
        .rsplit('\n')
        .next()
        .unwrap_or("");
    if code == 0 && is_id(aid) {
        return Ok(aid.to_string());
    }
    // The reason lands in log lines and ask text: printable ASCII, 200 characters at most.
    let line = stderr.lines().find(|l| !l.is_empty()).unwrap_or("");
    let line: String = line
        .chars()
        .filter(|c| (' '..='~').contains(c))
        .take(200)
        .collect();
    Err(format!("exit {code}: {line}"))
}

/// The id in "ask <id> stands for it", the first letter either case.
fn standing(stderr: &str) -> Option<&str> {
    stderr.match_indices(" stands for it").find_map(|(at, _)| {
        let head = &stderr[..at];
        let id = &head[head.rfind(' ')? + 1..];
        let word = head[..head.len() - id.len()]
            .trim_end()
            .rsplit(' ')
            .next()?;
        (is_id(id) && word.eq_ignore_ascii_case("ask")).then_some(id)
    })
}

/// The project an item's asks go to: its board's (`agent-core project board`), else its own, else agent-runtime.
pub(crate) fn board_of(project: &str) -> String {
    let board = project_map::Registry::from_path(&map_path())
        .map(|reg| project_board(&reg, project).0)
        .unwrap_or_default();
    [board.as_str(), project, "agent-runtime"]
        .into_iter()
        .find(|p| !p.is_empty())
        .unwrap_or_default()
        .to_string()
}

/// A post by `agent`, its root and map set, every other field empty: each caller fills in its own.
pub(crate) fn posting(agent: &str) -> Post<'_> {
    use std::sync::OnceLock;
    static PATHS: OnceLock<(std::path::PathBuf, std::path::PathBuf)> = OnceLock::new();
    let (root, map) = PATHS.get_or_init(|| (agent_core::asks::root(), map_path()));
    Post::to(root, map, agent)
}

/// ask_post: the id of the ask one headless `agent-ask post` took (an action included: the
/// ask that stands for it). No session owns a dispatch ask, so it runs with no session's identity. A fresh
/// id must read back. Err "exit <code>: <why>" when no ask took it.
pub(crate) fn ask_post(p: &Post) -> Result<String, String> {
    let id = post(p)?;
    match asks::read(p.root, &id) {
        Some(_) => Ok(id),
        None => Err(format!("exit 0: ask {id} does not read back")),
    }
}

/// `agent-ask drop <id> <why>`, run in this process: whether it took.
pub(crate) fn drop_ask(id: &str, why: &str) -> bool {
    super::TOOL.call(&["drop", id, why]).run().rc == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posted_reads_the_id_from_the_last_stdout_line_else_the_first_stderr_line() {
        assert_eq!(posted(0, b"posted\nkxL6vp\n", b""), Ok("kxL6vp".into()));
        assert_eq!(
            posted(1, b"", b"\nagent-ask: no such project\nmore\n"),
            Err("exit 1: agent-ask: no such project".into())
        );
        // NEGATIVE CONTROL: an id-shaped word from a failed post is no ask
        assert!(posted(1, b"kxL6vp\n", b"boom\n").is_err());
        assert_eq!(
            posted(1, b"", "bad\u{7}\u{e9}x\n".as_bytes()),
            Err("exit 1: badx".into())
        );
    }

    #[test]
    fn an_action_routed_or_joined_is_the_ask_that_stands_for_it() {
        let routed = b"agent-ask post: no ask filed: x is already an action on the human's sheet; ask Ab_1 stands for it while the row is open.\n";
        assert_eq!(posted(2, b"", routed), Ok("Ab_1".into()));
        assert_eq!(
            posted(2, b"", b"Ask kx9 stands for it while the row is open\n"),
            Ok("kx9".into())
        );
        // NEGATIVE CONTROL: only exit 2 says so, and only after the word ask
        assert!(posted(1, b"", routed).is_err());
        assert!(posted(2, b"", b"task kx9 stands for it\n").is_err());
    }
}
