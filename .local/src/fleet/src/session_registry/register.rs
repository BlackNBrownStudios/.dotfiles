//! `sessions register`, the Stop hook (stop-post.d/80-session-register.cmd): upsert this session's
//! line in `{project}/sessions.jsonl` of the sessions store, the registry every other verb reads.
//!
//! A session is registered when it edited, ran interactive, left its tree dirty or ran under
//! agentctl; a read-only headless one is not. The upsert drops this session's old line and the
//! lines of this host whose transcript is gone, keeps every other line byte for byte (an
//! unparseable one too), and renames a rewrite made beside the registry over it under its lock, so
//! a failed write leaves the registry as it was (ar-2779). It always exits 0: a Stop is never held.

use super::Env;
use crate::store::text::cut;
use agent_core::files::{self, Mode};
use agent_core::forge::remote::git;
use fleet_base::json::{self, Value};
use std::collections::BTreeSet;
use std::fs;
use std::io::{IsTerminal, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// What a registry line keeps of `agent-usage session <sid> --json`, in this order.
const USAGE_KEYS: [&str; 7] = [
    "cost_usd",
    "usage_source",
    "usage_partial",
    "tokens",
    "models",
    "cost_by_model",
    "duration_s",
];
/// How long a Stop waits on another writer's registry lock before writing anyway, as `flock -w 10` did.
const LOCK_SECS: u64 = 10; // mechanism: the bash hook's wait, unmeasured

pub(super) fn register(env: &Env) -> i32 {
    let mut payload = String::new();
    if !std::io::stdin().is_terminal() {
        let _ = std::io::stdin().read_to_string(&mut payload);
    }
    if let Some(hook) = Hook::from_env(&payload) {
        hook.register(&env.root, agent_core::now());
    }
    0
}

/// One Stop's facts: the payload's, the environment's and the usage reader's.
struct Hook {
    sid: String,
    transcript: String,
    project_dir: PathBuf,
    project: String,
    history: PathBuf,
    agentctl: String,
    harness: String,
    /// This machine's roster name; empty prunes nothing and stamps no host.
    host: String,
    usage: fn(&str) -> Option<Value>,
}

impl Hook {
    fn from_env(payload: &str) -> Option<Hook> {
        let p = json::parse(payload)?;
        if p.at("stop_hook_active") == &Value::Bool(true) {
            return None;
        }
        let field = |k: &str| match p.at(k) {
            Value::Null | Value::Bool(false) => String::new(),
            v => v.text(),
        };
        let (sid, transcript) = (field("session_id"), field("transcript_path"));
        if sid.is_empty() || !Path::new(&transcript).is_file() {
            return None;
        }
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        let project_dir = PathBuf::from(
            var("CLAUDE_PROJECT_DIR")
                .or(var("PWD"))
                .unwrap_or(".".into()),
        );
        let config = var("CLAUDE_CONFIG_DIR").map_or_else(
            || agent_core::session::home().join(".claude"),
            PathBuf::from,
        );
        Some(Hook {
            project: project_map::project_for_path(&project_dir.to_string_lossy()),
            project_dir,
            sid,
            transcript,
            history: config.join("history.jsonl"),
            agentctl: var("AGENTCTL_NAME").unwrap_or_default(),
            harness: var("AGENT_HARNESS").unwrap_or("claude".into()),
            host: crate::hosts::this_host(),
            usage: agent_usage,
        })
    }

    /// (a dirty tree, the head commit cut to 100) of the project dir; nothing outside git.
    fn git_facts(&self) -> (bool, String) {
        let dir = match self.project_dir.is_dir() {
            true => self.project_dir.to_string_lossy().into_owned(),
            false => String::new(),
        };
        if git(&dir, &["rev-parse", "--git-dir"]).is_none() {
            return (false, String::new());
        }
        let dirty = git(&dir, &["diff", "--quiet", "HEAD"]).is_none()
            || git(&dir, &["diff", "--cached", "--quiet"]).is_none();
        let head =
            git(&dir, &["log", "-1", "--format=%h %s"]).map_or(String::new(), |h| cut(&h, 100));
        (dirty, head)
    }

    /// Upsert the line under `root`; None where the bash hook exited early.
    fn register(&self, root: &Path, now: i64) -> Option<()> {
        let mut project = self.project.clone();
        // A reaped worktree's dir is gone, so its name resolves to a project of its own: stay
        // under the one an earlier Stop recorded.
        if !self.project_dir.is_dir() {
            project = prior_project(root, &self.sid, &project).unwrap_or(project);
        }
        let Scan {
            edits,
            interactive,
            title,
        } = Scan::read(Path::new(&self.transcript))?;
        let (dirty, head) = self.git_facts();
        if edits < 1 && !interactive && !dirty && self.agentctl.is_empty() {
            return None;
        }
        let title = cut(&title.replace('\n', " "), 100);
        let s = |v: &str| Value::Str(v.to_string());
        let mut row = Value::obj(vec![
            ("session_id", s(&self.sid)),
            ("project", s(&project)),
            ("transcript", s(&self.transcript)),
            ("resume", s(&format!("cl -r {}", self.sid))),
            ("first_prompt", s(&first_prompt(&self.history, &self.sid))),
            ("edits", Value::Num(edits as f64)),
            ("head_commit", s(&head)),
            ("title", s(title.trim_end())),
            ("updated", Value::Num(now as f64)),
            ("harness", s(&self.harness)),
        ]);
        for (k, v) in [("agentctl", &self.agentctl), ("host", &self.host)] {
            if !v.is_empty() {
                row.put(k, s(v));
            }
        }
        if let Some(u) = (self.usage)(&self.sid) {
            for k in USAGE_KEYS {
                row.put(k, u.at(k).clone());
            }
        }
        self.upsert(&root.join(&project), &row)
    }

    /// Under the registry's lock: the lines that stay, then `row`, written whole.
    fn upsert(&self, reg_dir: &Path, row: &Value) -> Option<()> {
        fs::create_dir_all(reg_dir).ok()?;
        let reg = reg_dir.join("sessions.jsonl");
        let lock = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(files::with_suffix(&reg, ".lock"))
            .ok()?;
        let _held = files::flock_within(lock, Mode::Exclusive, LOCK_SECS);
        let mut body = match reg.is_file() {
            true => kept(&fs::read(&reg).ok()?, &self.sid, &self.host),
            false => Vec::new(),
        };
        body.extend_from_slice(format!("{}\n", row.to_json()).as_bytes());
        files::replace(&reg, body).ok()
    }
}

/// `agent-usage session <sid> --json` when it answers with an object.
fn agent_usage(sid: &str) -> Option<Value> {
    let out = fleet_base::output(
        Command::new("agent-usage")
            .args(["session", sid, "--json"])
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    )
    .ok()?;
    json::parse(&String::from_utf8_lossy(&out.stdout)).filter(|v| matches!(v, Value::Obj(_)))
}

/// The project of the first registry, other than `project`'s, that holds a line of `sid`.
fn prior_project(root: &Path, sid: &str, project: &str) -> Option<String> {
    let needle = format!("\"session_id\":\"{sid}\"");
    let mut names: Vec<String> = fs::read_dir(root)
        .ok()?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.') && n != project)
        .collect();
    names.sort();
    names.into_iter().find(|n| {
        fs::read(root.join(n).join("sessions.jsonl"))
            .is_ok_and(|b| String::from_utf8_lossy(&b).contains(&needle))
    })
}

/// What one streamed pass over the transcript gives: its edit calls, whether the CLI ran it, and
/// its newest ai-title. Line by line, so a transcript of hundreds of MB is never held whole; only
/// a line that can matter is decoded and parsed.
struct Scan {
    edits: usize,
    interactive: bool,
    title: String,
}

impl Scan {
    fn read(path: &Path) -> Option<Self> {
        use std::io::BufRead;
        let file = fs::File::open(path).ok()?;
        let mut s = Scan {
            edits: 0,
            interactive: false,
            title: String::new(),
        };
        let has = |l: &[u8], n: &str| l.windows(n.len()).any(|w| w == n.as_bytes());
        for line in std::io::BufReader::new(file)
            .split(b'\n')
            .map_while(Result::ok)
        {
            s.interactive = s.interactive || has(&line, "\"entrypoint\":\"cli\"");
            if has(&line, "\"type\":\"ai-title\"") {
                if let Some(v) = json::parse(&String::from_utf8_lossy(&line)) {
                    s.title = v.str_at("aiTitle").to_string();
                }
            } else if has(&line, "\"type\":\"assistant\"") && has(&line, "\"type\":\"tool_use\"") {
                s.edits += json::parse(&String::from_utf8_lossy(&line)).map_or(0, |v| edits(&v));
            }
        }
        Some(s)
    }
}

/// The edit tool calls: tool_use blocks of an edit tool in an assistant line's content array, not
/// the tool schemas and other lines that name one (ar-143).
fn edits(v: &Value) -> usize {
    v.dig(&["message", "content"])
        .items()
        .iter()
        .filter(|b| b.str_at("type") == "tool_use")
        .filter(|b| agent_core::transcript::is_edit_tool(b.str_at("name")))
        .count()
}

/// The first prompt of `sid` in the account's history that is not a slash command, else its first
/// prompt of any kind, on one line and cut to 140 characters.
fn first_prompt(history: &Path, sid: &str) -> String {
    let text = fs::read(history)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let mine: Vec<Value> = text
        .lines()
        .filter_map(json::parse)
        .filter(|v| v.str_at("sessionId") == sid)
        .collect();
    let typed = mine
        .iter()
        .find_map(|v| v.at("display").as_str().filter(|d| !d.starts_with('/')));
    let first = match typed {
        Some(d) => d.to_string(),
        None => mine
            .first()
            .map_or(String::new(), |v| v.at("display").text()),
    };
    cut(&first.trim_end_matches('\n').replace('\n', " "), 140)
}

/// The first `n` characters of `s`.
/// The registry's lines that stay: every non-empty line, verbatim, except this session's own and
/// those of this host whose transcript is not on disk.
fn kept(old: &[u8], sid: &str, host: &str) -> Vec<u8> {
    let rows: Vec<(&[u8], Value)> = old
        .split(|b| *b == b'\n')
        .filter(|l| !l.is_empty())
        .map(|l| {
            (
                l,
                std::str::from_utf8(l)
                    .ok()
                    .and_then(json::parse)
                    .unwrap_or_default(),
            )
        })
        .collect();
    let mine = |v: &Value| !host.is_empty() && v.at("host").as_str() == Some(host);
    let dead: BTreeSet<&str> = rows
        .iter()
        .filter(|(_, v)| mine(v))
        .filter_map(|(_, v)| v.at("transcript").as_str())
        .filter(|p| !Path::new(p).is_file())
        .collect();
    let mut out = Vec::with_capacity(old.len());
    for (raw, v) in &rows {
        let gone = mine(v)
            && v.at("transcript")
                .as_str()
                .is_some_and(|t| dead.contains(t));
        if v.at("session_id").as_str() != Some(sid) && !gone {
            out.extend_from_slice(raw);
            out.push(b'\n');
        }
    }
    out
}

#[cfg(test)]
#[path = "register_tests.rs"]
mod tests;
