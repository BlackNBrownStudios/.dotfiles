//! What the queue asks of the ask tool and cannot answer itself: whether the human typed some words
//! in this session (`said`), an ask filed for the human (`post`), and one closed once it is moot (`close`). The queue is the layer below
//! agent-ask, so it names no ask tool: `bin/agent-queue.rs` connects agent-ask's (ask/forqueue.rs)
//! as the process starts, and so must a tool that
//! runs `add --plan`, `settle-after` or a quoted drop in its own process (`queue::TOOL`). An ask's own fields the queue reads itself (asks.rs).

use std::path::Path;
use std::sync::OnceLock;

/// An ask to file, by no session: its asker is the queue, so its `resume` runs with no window.
pub struct Post<'a> {
    pub root: &'a Path,
    pub map: &'a Path,
    /// Empty: agent-ask's own project of the working directory.
    pub project: &'a str,
    /// Empty: the project's own profile.
    pub profile: &'a str,
    pub kind: &'a str,
    pub options: &'a str,
    pub recommend: &'a str,
    /// `--human-yes`: an approval whose reader takes only the human's answer, so no judge gives one.
    pub human_yes: bool,
    pub why: &'a str,
    pub context: &'a str,
    pub resume: &'a str,
    /// Empty: no `--task`; else the queue item it holds.
    pub task: &'a str,
    /// Empty: no `--blocker`; else the key a second post on the same blocker joins.
    pub blocker: &'a str,
    /// Empty: no `--agent`, so agent-ask names none; else the tool the ask is filed for.
    pub agent: &'a str,
    pub question: &'a str,
}

impl<'a> Post<'a> {
    /// A post by `agent` to this ask root and project map, every other field empty: each caller fills in
    /// its own with `..Post::to(root, map, agent)`, so no caller spells out the fields it leaves unset.
    /// `agent` names the code that asks, no session's: checks/human_backlog.rs counts asks by it.
    pub fn to(root: &'a Path, map: &'a Path, agent: &'a str) -> Self {
        Post {
            root,
            map,
            project: "",
            profile: "",
            kind: "",
            options: "",
            recommend: "",
            human_yes: false,
            why: "",
            context: "",
            resume: "",
            task: "",
            blocker: "",
            agent,
            question: "",
        }
    }
}

/// The ask tool's side.
pub struct AskTool {
    /// Ok when the human typed `quote` in this attended session since `since` (epoch seconds), else
    /// what is missing.
    pub said: fn(since: i64, quote: &str) -> Result<(), String>,
    /// The new ask's id, or why none was filed.
    pub post: fn(&Post) -> Result<String, String>,
    /// Cancel ask `id` under `root` for the queue while it is still pending, `why` its reason; else why not.
    pub close: fn(root: &Path, id: &str, why: &str) -> Result<(), String>,
}

static TOOL: OnceLock<AskTool> = OnceLock::new();

/// Connect the ask tool: once, before any verb runs.
pub fn connect(tool: AskTool) {
    let _ = TOOL.set(tool);
}

fn tool() -> Result<&'static AskTool, String> {
    TOOL.get()
        .ok_or_else(|| "no ask tool is connected to this program".to_string())
}

pub(super) fn said(since: i64, quote: &str) -> Result<(), String> {
    (tool()?.said)(since, quote)
}

pub(super) fn post(p: &Post) -> Result<String, String> {
    (tool()?.post)(p)
}

pub(super) fn close(root: &Path, id: &str, why: &str) -> Result<(), String> {
    (tool()?.close)(root, id, why)
}

#[cfg(test)]
mod tests {
    #[test]
    fn with_no_tool_connected_both_calls_say_so() {
        // The crate's tests connect none, so a verb that asks fails in words and files nothing.
        assert!(super::said(0, "drop it")
            .unwrap_err()
            .contains("no ask tool"));
    }
}
