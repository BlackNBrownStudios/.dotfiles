//! Rules over a Claude transcript JSONL: the chooser row (summary, mode, plan), the fleet facts
//! `list --json` adds, the open question, time use and the turn around an ask. Each rule is
//! defined once here; every view reads it through this module.

use std::collections::VecDeque;
use std::path::Path;

use serde_json::Value;

mod ask;
mod human;
mod plan;
mod prompt;
pub mod prs;
mod read;
mod said;
#[cfg(test)]
mod test_util;
mod time_use;
mod usage;

pub use ask::{
    asks_human_at, dialog_this_turn_at, open_plan_at, open_question_at, running_turn_start_at,
    Question,
};
pub use human::{human_said_at, HumanSaid};
pub use prompt::queued_prompt;
pub use read::{clip, iso_epoch, str_of, tool_input};
pub use said::{said_around_at, Said};
pub use time_use::{time_use_at, Commands, TimeUse};
pub use usage::{context_window, edit_tools_re, is_edit_tool, uses, Uses};

use crate::lines::one_line;
use crate::prefixes::conf_lines;
use plan::{plan_file, plan_line, plan_slug};
use prompt::human_at;
use read::{read, truncate, turns};
use said::doing_said;
use time_use::time_use_and_open_job;
use usage::{compactions, edited_files, last_entry, last_usage};

/// What a chooser row needs from the transcript, from one pass over it.
pub struct RowInfo {
    /// One-line summary of the most recent turn.
    pub summary: String,
    /// The permission mode it shows: plan, manual or neither.
    pub mode: Mode,
    /// The plan it works: the stem of `plan_file` (`new-curious-garden`), empty for none.
    pub plan_slug: String,
}

/// The row read in one pass as the transcript streams, keeping only what its three rules read:
/// the last turn of the last `TURNS_TAIL` lines, the last permission mode, and the lines
/// `plan_line` keeps. A
/// live session's transcript runs to tens of MB and `agent::live` reads one per session side by
/// side, so reading each whole held hundreds of MB at once and grew agent-web past 1 GB
/// (agent-web-bug-bash-1207). The answer is the one the whole text gives (`row_info_of`).
pub fn row_info(path: &Path) -> RowInfo {
    let (mut tail, mut mode, mut kept, mut prompt_open) = (
        VecDeque::with_capacity(read::TURNS_TAIL),
        None,
        String::new(),
        true,
    );
    let whole = read::each_line(path, |l| {
        if l.contains(PERMISSION_MODE) {
            mode = mode_of(l).or(mode.take());
        }
        if plan_line(l, &mut prompt_open) {
            kept.push_str(l);
            kept.push('\n');
        }
        // One pass: the last TURNS_TAIL lines ride in a ring, each new one reusing the oldest's buffer.
        let mut slot = if tail.len() == read::TURNS_TAIL {
            tail.pop_front().unwrap_or_default()
        } else {
            String::new()
        };
        slot.clear();
        slot.push_str(l);
        tail.push_back(slot);
    });
    if !whole {
        return row_info_of("");
    }
    let last_turn = tail.iter().rev().find_map(|l| read::turn(l));
    RowInfo {
        summary: last_turn.map_or_else(|| NO_EVENTS.to_string(), |v| summarize(&v)),
        mode: Mode::of(mode.as_deref()),
        plan_slug: plan_slug(&plan_file(&kept)),
    }
}

/// The row from a transcript's whole text.
fn row_info_of(text: &str) -> RowInfo {
    RowInfo {
        summary: last_event_in(text),
        mode: Mode::of(permission_mode(text).as_deref()),
        plan_slug: plan_slug(&plan_file(text)),
    }
}

/// What `list --json` adds for fleet-sessions: context size, model, plan file, when the
/// session last wrote an entry, and the files it edited.
pub struct FleetInfo {
    /// input + cache_read + cache_creation tokens on the last main-thread assistant turn.
    pub context_tokens: u64,
    pub model: String,
    /// The session's plan file, empty when it has none.
    pub plan_file: String,
    /// Epoch seconds of the newest entry `timestamp`, None when no entry carries one.
    /// The file's mtime is not this: it moves about hourly with no new lines.
    pub last_entry: Option<u64>,
    /// Absolute paths the session changed through an edit tool (edit-tools.conf),
    /// in first-edit order. fleet-sessions counts only these as its dirt in a shared checkout.
    pub edited_files: Vec<String>,
    pub time_use: TimeUse,
    /// What the session is waiting on right now, from the jobs still open at its last entry:
    /// `human`, `gate`, `test`, `build`, `agent` (a background subagent), `jobs` (any other
    /// command) or `none`. Only the class, never the command. fleet-sessions trusts a `gate`,
    /// `test`, `build` or `agent` shell for longer than a `jobs` one, which is a sleep loop or a
    /// watch on a file.
    pub open_job: &'static str,
    /// The last main-thread tool call, `<Tool>: <description>`, empty when there is none.
    pub doing: String,
    /// The last main-thread assistant text on one line, clipped to `SAID_CHARS`.
    pub said: String,
    /// The session's last turn ended asking the human something: a question, a step to take or
    /// an open dialog (`asks_human`, the Stop check's rule). fleet-sessions reads an idle session
    /// with it as NEEDS, not STALLED.
    pub asks_human: bool,
    /// The kind of the dialog or question open at its last entry (`Question::kind`: `choice`, `plan`,
    /// `tool`, `text`), empty when none. The one read of it: a worker's row carries it to the holder.
    pub dialog: &'static str,
    /// How many times the context was compacted.
    pub compactions: u64,
    /// Epoch seconds of the newest prompt the human typed (`human_at`), None when there is none.
    pub human_at: Option<u64>,
}

pub fn fleet_info(path: &Path) -> FleetInfo {
    let text = read(path);
    let (context_tokens, model) = last_usage(&text);
    let (doing, said) = doing_said(&text);
    let (time_use, open_job) = time_use_and_open_job(&text);
    FleetInfo {
        context_tokens,
        model,
        plan_file: plan_file(&text),
        last_entry: last_entry(&text),
        edited_files: edited_files(&text),
        time_use,
        open_job,
        doing,
        said,
        asks_human: ask::asks_human(&text),
        dialog: ask::open_question(&text).map_or("", |q| q.kind),
        compactions: compactions(&text),
        human_at: human_at(&text),
    }
}

/// The model the session's last main-thread turn ran on, as the alias a queue item names
/// (`model_alias`); empty when no turn records one yet. agent-queue stamps it on an item a hand
/// session starts, as fleet-dispatch start stamps the model it launched with.
pub fn main_model(path: &Path) -> String {
    match last_usage(&read(path)).1 {
        m if m.is_empty() => m,
        m => model_alias(&m),
    }
}

/// The alias a queue item and the models report name a model by: `claude-opus-4-1` is `opus`;
/// any other name is itself.
pub fn model_alias(m: &str) -> String {
    let Some(rest) = m.strip_prefix("claude-") else {
        return m.to_string();
    };
    let f = rest.bytes().take_while(u8::is_ascii_lowercase).count();
    if f > 0 && rest.as_bytes().get(f) == Some(&b'-') {
        rest[..f].to_string()
    } else {
        m.to_string()
    }
}

const NO_EVENTS: &str = "(no events)";

/// One-line summary of the most recent turn, for the chooser row.
fn last_event_in(text: &str) -> String {
    match turns(text).last() {
        None => NO_EVENTS.to_string(),
        Some(v) => summarize(v),
    }
}

/// The permission mode a row marks. Manual is Claude's `default` mode, which
/// `sessions manual-mode` makes investigate-only: the session answers and changes nothing,
/// so a tab left in it does no work on its own. `acceptEdits`, bypass and the rest are `Other`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Other,
    Plan,
    Manual,
}

impl Mode {
    pub fn of(permission_mode: Option<&str>) -> Mode {
        match permission_mode {
            Some("plan") => Mode::Plan,
            Some("default") => Mode::Manual,
            _ => Mode::Other,
        }
    }

    /// Its one-letter mark (`P`, `M`), empty for `Other`; also its map-file field.
    pub fn mark(self) -> &'static str {
        match self {
            Mode::Plan => "P",
            Mode::Manual => "M",
            Mode::Other => "",
        }
    }

    pub fn from_mark(mark: &str) -> Mode {
        match mark {
            "P" => Mode::Plan,
            "M" => Mode::Manual,
            _ => Mode::Other,
        }
    }
}

/// The session's current permission mode (`plan`, `default`, `bypassPermissions`,
/// ...): the last line carrying one. `~/.claude/sessions/<pid>.json` does not
/// record it, but Claude writes a `permission-mode` entry with every turn's
/// metadata (and stamps it on each prompt), so this trails a Shift+Tab toggle
/// by at most one turn. It is still right when a dialog hides the pane's footer.
const PERMISSION_MODE: &str = "\"permissionMode\"";

fn permission_mode(text: &str) -> Option<String> {
    text.lines()
        .rev()
        .filter(|l| l.contains(PERMISSION_MODE))
        .find_map(mode_of)
}

/// The top-level `permissionMode` line `l` records, None when it records none.
fn mode_of(l: &str) -> Option<String> {
    serde_json::from_str::<Value>(l)
        .ok()?
        .get("permissionMode")?
        .as_str()
        .map(str::to_string)
}

fn summarize(v: &Value) -> String {
    if v.get("type").and_then(Value::as_str) == Some("assistant") {
        let Some(c) = v.pointer("/message/content/0") else {
            return "asst: ?".to_string();
        };
        match c.get("type").and_then(Value::as_str) {
            Some("tool_use") => {
                format!(
                    "tool: {}",
                    c.get("name").and_then(Value::as_str).unwrap_or("?")
                )
            }
            Some("text") => format!(
                "say: {}",
                truncate(
                    &one_line(c.get("text").and_then(Value::as_str).unwrap_or("")),
                    300
                )
            ),
            other => format!("asst: {}", other.unwrap_or("?")),
        }
    } else {
        "user: input".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcript::test_util::*;
    use std::fs;

    #[test]
    fn summarizes_tool_use() {
        let p = tmpfile(
            "tool",
            &[
                r#"{"type":"user","message":{"content":"hi"}}"#,
                r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Bash"}]}}"#,
            ],
        );
        assert_eq!(last_event_in(&read(&p)), "tool: Bash");
        fs::remove_file(&p).ok();
    }

    #[test]
    fn summarizes_text_and_missing() {
        let p = tmpfile(
            "text",
            &[
                r#"{"type":"assistant","message":{"content":[{"type":"text","text":"hello  world"}]}}"#,
            ],
        );
        assert_eq!(last_event_in(&read(&p)), "say: hello world");
        fs::remove_file(&p).ok();
        assert_eq!(
            last_event_in(&read(Path::new("/no/such/file.jsonl"))),
            "(no events)"
        );
    }

    #[test]
    fn plan_mode_follows_the_last_mode_line() {
        let p = tmpfile(
            "plan",
            &[
                r#"{"type":"permission-mode","permissionMode":"bypassPermissions"}"#,
                r#"{"type":"user","permissionMode":"plan","message":{"content":"plan it"}}"#,
                r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Read"}]}}"#,
            ],
        );
        let info = row_info(&p);
        assert_eq!(info.mode, Mode::Plan);
        assert_eq!(info.summary, "tool: Read");
        fs::remove_file(&p).ok();

        // Leaving plan mode (ExitPlanMode approved) writes a newer mode line.
        let p = tmpfile(
            "built",
            &[
                r#"{"type":"permission-mode","permissionMode":"plan"}"#,
                r#"{"type":"permission-mode","permissionMode":"bypassPermissions"}"#,
            ],
        );
        assert_eq!(row_info(&p).mode, Mode::Other);
        fs::remove_file(&p).ok();

        // Shift+Tab back to manual (`default`) marks it manual; acceptEdits is not manual.
        let p = tmpfile(
            "manual",
            &[
                r#"{"type":"permission-mode","permissionMode":"bypassPermissions"}"#,
                r#"{"type":"permission-mode","permissionMode":"default"}"#,
            ],
        );
        assert_eq!(row_info(&p).mode, Mode::Manual);
        fs::remove_file(&p).ok();
        let p = tmpfile(
            "edits",
            &[r#"{"type":"permission-mode","permissionMode":"acceptEdits"}"#],
        );
        assert_eq!(row_info(&p).mode, Mode::Other);
        fs::remove_file(&p).ok();

        assert_eq!(row_info(Path::new("/no/such/file.jsonl")).mode, Mode::Other);
    }

    #[test]
    fn the_streamed_row_is_the_one_the_whole_text_gives() {
        let row = |p: &Path| {
            let (a, b) = (row_info(p), row_info_of(&read(p)));
            assert_eq!(
                (&a.summary, a.mode, &a.plan_slug),
                (&b.summary, b.mode, &b.plan_slug)
            );
            a
        };
        let filler = r#"{"type":"progress","data":{"n":1}}"#;
        let mut lines = vec![
            r#"{"type":"permission-mode","permissionMode":"plan"}"#,
            r#"{"type":"user","message":{"content":"work /h/.claude/plans/handed.md"}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"on it"}]}}"#,
            r#"{"type":"attachment","attachment":{"planFilePath":"/h/.claude/plans/mode-file.md"}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Write","input":{"file_path":"~/.claude/plans/mine.md","content":"x"}}]}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Edit","input":{"file_path":"~/.claude/plans/mine.md","old_string":"x","new_string":"y"}}]}}"#,
            r#"{"type":"user","message":{"content":"grep "permissionMode" says nothing"}}"#,
        ];
        // The last turn sits past the tail `turns` reads, so the row has no event.
        lines.extend(std::iter::repeat_n(filler, read::TURNS_TAIL));
        let p = tmpfile("streamed-long", &lines);
        let a = row(&p);
        assert_eq!(
            (a.summary.as_str(), a.mode, a.plan_slug.as_str()),
            ("(no events)", Mode::Plan, "mine")
        );
        fs::remove_file(&p).ok();

        // A turn inside the tail, a CRLF line and no final newline read as the whole text does.
        lines.push(r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Read","input":{}}]}}"#);
        lines.push("{\"type\":\"permission-mode\",\"permissionMode\":\"default\"}\r");
        let p = tmpfile("streamed-tail", &lines);
        let a = row(&p);
        assert_eq!((a.summary.as_str(), a.mode), ("tool: Read", Mode::Manual));
        fs::write(&p, lines.join("\n")).unwrap();
        row(&p);
        // A line that is not UTF-8 is no event, and the same row comes either way.
        fs::write(&p, b"\xff\n").unwrap();
        assert_eq!(row(&p).summary, "(no events)");
        fs::write(&p, b"\xff\n{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"name\":\"Read\",\"input\":{}}]}}\n").unwrap();
        assert_eq!(row(&p).summary, "tool: Read");
        fs::remove_file(&p).ok();
        row(Path::new("/no/such/file.jsonl"));
    }

    #[test]
    fn the_row_names_its_plan_by_slug() {
        let p = tmpfile(
            "slug",
            &[
                r#"{"type":"assistant","planFilePath":"/h/.claude/plans/new-curious-garden.md","message":{"content":[]}}"#,
            ],
        );
        assert_eq!(row_info(&p).plan_slug, "new-curious-garden");
        fs::remove_file(&p).ok();
        assert_eq!(row_info(Path::new("/no/such/file.jsonl")).plan_slug, "");
    }

    #[test]
    fn fleet_info_reads_usage_and_plan() {
        let p = tmpfile(
            "fleet",
            &[
                r#"{"type":"assistant","message":{"model":"claude-opus-5-5","usage":{"input_tokens":2,"cache_read_input_tokens":100,"cache_creation_input_tokens":8}}}"#,
                r#"{"type":"attachment","attachment":{"planFilePath":"/h/.claude/plans/older.md"}}"#,
                r#"{"type":"attachment","attachment":{"planFilePath":"/h/.claude/plans/mine.md"}}"#,
                r#"{"type":"user","message":{"content":"see /h/.claude/plans/other.md and /h/.claude/plans/other.md"}}"#,
                r#"{"type":"assistant","isSidechain":true,"message":{"model":"claude-haiku-5-5","usage":{"input_tokens":5}}}"#,
                r#"{"type":"assistant","message":{"model":"<synthetic>","usage":{"input_tokens":0}}}"#,
            ],
        );
        let info = fleet_info(&p);
        assert_eq!(info.context_tokens, 110);
        assert_eq!(info.model, "claude-opus-5-5");
        assert_eq!(info.plan_file, "/h/.claude/plans/mine.md");
        fs::remove_file(&p).ok();
    }

    #[test]
    fn main_model_is_the_last_main_turns_alias() {
        let p = tmpfile(
            "model",
            &[
                r#"{"type":"assistant","message":{"model":"claude-sonnet-5-5","usage":{"input_tokens":1}}}"#,
                r#"{"type":"assistant","message":{"model":"claude-opus-5-5","usage":{"input_tokens":2}}}"#,
                r#"{"type":"assistant","isSidechain":true,"message":{"model":"claude-haiku-5-5","usage":{"input_tokens":5}}}"#,
            ],
        );
        assert_eq!(main_model(&p), "opus");
        fs::remove_file(&p).ok();
        assert_eq!(main_model(Path::new("/no/such/file.jsonl")), "");
    }

    #[test]
    fn a_model_alias_is_its_family() {
        assert_eq!(model_alias("claude-opus-4-1"), "opus");
        assert_eq!(model_alias("claude-sonnet-5-5"), "sonnet");
        assert_eq!(model_alias("claude-4-opus"), "claude-4-opus");
        assert_eq!(model_alias("claude-opus"), "claude-opus");
        assert_eq!(model_alias("gpt-5"), "gpt-5");
    }
}
