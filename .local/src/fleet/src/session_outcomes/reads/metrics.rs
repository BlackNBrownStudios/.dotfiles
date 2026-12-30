//! One pass over a Claude transcript, one JSON object out: what the session ran, was refused and spent,
//! from the transcript's structure. A line that is no JSON is skipped, not fatal: a transcript cut off by
//! a crash is the session this feed most needs to see.
//!
//! - `prs`: agent-core `transcript/prs.rs`, its subagents' transcripts included. Claude Code also writes a
//!   pr-link for a PR URL it only saw printed, so `run` drops a claim in a repo gh cannot resolve.
//! - `entrypoint`: the first one a record carries; "sdk-cli" is a headless `claude -p`.
//! - `corrections.lessons_written`: the rule is "after ANY correction, update lessons". Most land as
//!   `cat >>` through Bash, not an edit tool, so both count.
//! - `plan_gate`: ExitPlanMode calls, and how many of them agent-queue plan-standard denied; the human rejecting a
//!   plan is `hard_errors.denied`.
//! - `guards`: each hook denial by the hook's name. A hook whose reason starts with `<name>: ` is counted
//!   and one that does not is invisible.
//! - `activity`: a test run is a test command at the start of a Bash line, so a commit message naming one
//!   does not count. An API message's records repeat its usage, so each id counts once, and tokens include
//!   cache reads, as the bill does. Tokens after the last edit are what it spent past its last commit or
//!   change to anything but its own notes; a commit counts because an edit made through Bash is no edit
//!   call of its own. A compaction is split by what triggered it.
//! - `uses`: what it reached for, by name. A subagent's own calls are in its transcript, not here;
//!   `claude-recall stats` folds those in.
//! - `subagent_runs`: each subagent transcript's agent type, model and start (`subagents.rs`).
//! - `effort`: the reasoning effort the last assistant line ran at (Claude Code writes `effort` on each);
//!   `effort_mixed` is true when the session's lines name more than one.

use super::{claims_value, subagents, subagents_dir};
use crate::ask::sys::{run, Opt};
use crate::claude_end::is_api_error;
use agent_core::transcript::{is_edit_tool, prs::session_prs, Commands};
use fleet_base::ere::Ere;
use fleet_base::json::{self, count, head, Value};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader};
use std::path::Path;

const INTERRUPT: &str = "[Request interrupted by user";
const REFUSED: &str = "The user doesn't want to proceed";
/// A lesson file, as a transcript spells its path.
const LESSONS: &str = "/.agent/lessons/";
/// The session's own notes: a change there is not the work.
const NOTES: [&str; 3] = ["/.agent/", "/.claude/plans/", "/.claude/projects/"];

/// Which lesson sigs a transcript's commands hit, in the order they did. A lesson's `sig` is a jq regex
/// its author wrote, so jq reads it; one it cannot compile hits nothing.
const SIG_HITS: &str = r#".sigs as $sigs | [.cmds[] as $c | $sigs[] | select($c.day > .since)
  | select(.sig as $re | try ($c.cmd | test($re)) catch false) | .sig]"#;

/// Reads transcripts with one set of patterns, command classes and lesson sigs.
pub struct Reader {
    /// `{sig, since}` of each lesson that carries a sig.
    pub sigs: Vec<Value>,
    commands: Commands,
    commit: Ere,
    lesson_append: Ere,
    row_done: Ere,
    slash_start: Ere,
    slash_name: Ere,
    stop_guard: Ere,
    tool_guard: Ere,
}

impl Reader {
    pub fn new(commands: Commands) -> Reader {
        Reader {
            sigs: Vec::new(),
            commands,
            commit: Ere::new(r"\bgit\s+commit\b"),
            lesson_append: Ere::new(r"(>>|tee\s+-a)\s*\S*\.agent/lessons/"),
            row_done: Ere::new("\\bnotes\\s+ptask\\b[^\n]*\\sdone\\b"),
            slash_start: Ere::new(r"^\s*<command-(name|message)>"),
            slash_name: Ere::new("^/?([^<[:space:]]+)</command-name>"),
            stop_guard: Ere::new("^Stop hook feedback:\n([a-z][a-z0-9-]+): "),
            tool_guard: Ere::new("^PreToolUse:([A-Za-z_]+) hook error: ([a-z][a-z0-9-]+): "),
        }
    }

    /// The transcript's metrics; Err when it, or a subagent's, cannot be read.
    pub fn read(&self, path: &Path) -> Result<Value, String> {
        let prs = session_prs(path)?;
        let subagent_runs = subagents::runs(&subagents_dir(path))?;
        let unread = |e: std::io::Error| format!("{}: unreadable ({e})", path.display());
        let mut file = BufReader::new(std::fs::File::open(path).map_err(unread)?);
        let mut seen = Fold::new(self);
        let mut line = Vec::new();
        while file.read_until(b'\n', &mut line).map_err(unread)? > 0 {
            if let Some(r) = json::parse(&String::from_utf8_lossy(&line)) {
                seen.record(&r);
            }
            line.clear();
        }
        let mut m = seen.finish(claims_value(&prs))?;
        m.put("subagent_runs", subagent_runs);
        Ok(m)
    }

    fn sig_hits(&self, cmds: Vec<Value>) -> Result<Vec<String>, String> {
        if self.sigs.is_empty() || cmds.is_empty() {
            return Ok(vec![]);
        }
        let input = Value::obj(vec![
            ("sigs", Value::Arr(self.sigs.clone())),
            ("cmds", Value::Arr(cmds)),
        ])
        .to_json();
        let opt = Opt {
            stdin: Some(&input),
            ..Opt::default()
        };
        let got = run(&["jq", "-c", SIG_HITS], &opt);
        match json::parse(got.out.trim()) {
            Some(hits) if got.ok() => Ok(hits.items().iter().map(Value::text).collect()),
            _ => Err(format!("lesson sigs unread (jq exit {})", got.code)),
        }
    }
}

/// Counts by name, in the order the names were first seen.
#[derive(Default)]
struct Tally(Vec<(String, usize)>);

impl Tally {
    fn add(&mut self, name: &str) {
        match self.0.iter_mut().find(|(n, _)| n == name) {
            Some((_, n)) => *n += 1,
            None => self.0.push((name.to_string(), 1)),
        }
    }

    fn value(self) -> Value {
        Value::Obj(self.0.into_iter().map(|(n, c)| (n, count(c))).collect())
    }
}

/// What the records read so far add up to.
struct Fold<'a> {
    with: &'a Reader,
    entrypoint: Value,
    interrupts: usize,
    /// Tool calls that write a lesson, or close a row (with proof or not), until their result says
    /// whether they did.
    lesson_ids: HashSet<String>,
    done_ids: HashMap<String, bool>,
    lessons_written: usize,
    proof: usize,
    unverified: usize,
    api_error: usize,
    denied: usize,
    tool_errors: usize,
    plan_exits: usize,
    plan_denied: usize,
    guards: Tally,
    /// `{day, cmd}` of each Bash call, for the lesson sigs.
    ran: Vec<Value>,
    tool_calls: usize,
    edit_calls: usize,
    test_runs: usize,
    ci_polls: usize,
    /// Tokens by API message id: the session's, and those since its last edit.
    messages: HashMap<String, f64>,
    since_edit: HashMap<String, f64>,
    auto: usize,
    manual: usize,
    subagents: Tally,
    skills: Tally,
    slash: Tally,
    effort: Value,
    efforts: HashSet<String>,
}

impl<'a> Fold<'a> {
    fn new(with: &'a Reader) -> Fold<'a> {
        Fold {
            with,
            entrypoint: Value::Null,
            interrupts: 0,
            lesson_ids: HashSet::new(),
            done_ids: HashMap::new(),
            lessons_written: 0,
            proof: 0,
            unverified: 0,
            api_error: 0,
            denied: 0,
            tool_errors: 0,
            plan_exits: 0,
            plan_denied: 0,
            guards: Tally::default(),
            ran: Vec::new(),
            tool_calls: 0,
            edit_calls: 0,
            test_runs: 0,
            ci_polls: 0,
            messages: HashMap::new(),
            since_edit: HashMap::new(),
            auto: 0,
            manual: 0,
            subagents: Tally::default(),
            skills: Tally::default(),
            slash: Tally::default(),
            effort: Value::Null,
            efforts: HashSet::new(),
        }
    }

    fn record(&mut self, r: &Value) {
        if self.entrypoint == Value::Null && r.at("entrypoint").as_str().is_some() {
            self.entrypoint = r.at("entrypoint").clone();
        }
        let content = r.at("message").at("content");
        match r.at("type").as_str() {
            Some("assistant") => self.assistant(r, content),
            Some("user") => self.user(content),
            Some("system") if r.at("subtype").as_str() == Some("compact_boundary") => {
                match r.at("compactMetadata").at("trigger").as_str() {
                    Some("manual") => self.manual += 1,
                    _ => self.auto += 1,
                }
            }
            _ => {}
        }
    }

    fn assistant(&mut self, r: &Value, content: &Value) {
        self.api_error += usize::from(is_api_error(r));
        if let Some(effort) = r.at("effort").as_str().filter(|e| !e.is_empty()) {
            self.efforts.insert(effort.to_string());
            self.effort = Value::Str(effort.to_string());
        }
        if let Some(id) = r.at("message").at("id").as_str() {
            let usage = r.at("message").at("usage");
            let spent = [
                "input_tokens",
                "cache_creation_input_tokens",
                "cache_read_input_tokens",
                "output_tokens",
            ];
            let tokens: f64 = spent.iter().map(|k| usage.at(k).f()).sum();
            self.messages.insert(id.to_string(), tokens);
            self.since_edit.insert(id.to_string(), tokens);
        }
        for call in of_type(content, "tool_use") {
            self.tool_calls += 1;
            self.tool(r, call);
        }
    }

    fn tool(&mut self, r: &Value, call: &Value) {
        let (name, input) = (
            call.at("name").as_str().unwrap_or_default(),
            call.at("input"),
        );
        match name {
            "ExitPlanMode" => self.plan_exits += 1,
            "Agent" | "Task" => match input.at("subagent_type") {
                Value::Null | Value::Bool(false) => self.subagents.add("general-purpose"),
                kind => self.subagents.add(&kind.text()),
            },
            "Skill" => {
                if let Some(skill) = input.at("skill").as_str() {
                    self.skills.add(skill);
                }
            }
            "Bash" => self.bash(
                r,
                call.at("id"),
                input.at("command").as_str().unwrap_or_default(),
            ),
            _ => {}
        }
        if is_edit_tool(name) {
            self.edit_calls += 1;
            let path = |k: &str| input.at(k).as_str();
            let file = path("file_path").or(path("notebook_path"));
            let file = file.unwrap_or_default();
            if !NOTES.iter().any(|n| file.contains(n)) {
                self.since_edit.clear();
            }
            if file.contains(LESSONS) {
                self.lesson_ids.insert(call.at("id").text());
            }
        }
    }

    fn bash(&mut self, r: &Value, id: &Value, cmd: &str) {
        let cwd = r.at("cwd").as_str().filter(|d| !d.is_empty());
        match self.with.commands.class(cmd, cwd) {
            "test" => self.test_runs += 1,
            "gate" => self.ci_polls += 1,
            _ => {}
        }
        if cmd.contains("commit") && self.with.commit.is_match(cmd) {
            self.since_edit.clear();
        }
        if self.with.lesson_append.is_match(cmd) {
            self.lesson_ids.insert(id.text());
        }
        if cmd.contains("ptask") && self.with.row_done.is_match(cmd) {
            let unverified = cmd.contains("--unverified");
            if unverified || cmd.contains("--proof") {
                self.done_ids.insert(id.text(), !unverified);
            }
        }
        if !self.with.sigs.is_empty() {
            let day = head(r.at("timestamp").as_str().unwrap_or_default(), 10);
            self.ran.push(Value::obj(vec![
                ("day", Value::Str(day.to_string())),
                ("cmd", Value::Str(cmd.to_string())),
            ]));
        }
    }

    fn user(&mut self, content: &Value) {
        let with = self.with;
        if of_type(content, "tool_result").next().is_none() {
            let typed = text_of(content);
            if with.slash_start.is_match(&typed) {
                for after in typed.split("<command-name>").skip(1) {
                    let name = with.slash_name.group(after, 1);
                    if !name.is_empty() {
                        self.slash.add(&name);
                    }
                }
            }
        }
        if let Some(text) = content.as_str() {
            self.interrupts += usize::from(text.starts_with(INTERRUPT));
            let guard = with.stop_guard.group(text, 1);
            if !guard.is_empty() {
                self.guards.add(&guard);
            }
            return;
        }
        for part in content.items() {
            match part.at("type").as_str() {
                Some("tool_result") => self.result(part),
                Some("text") => {
                    let text = part.at("text").as_str().unwrap_or_default();
                    self.interrupts += usize::from(text.starts_with(INTERRUPT));
                }
                _ => {}
            }
        }
    }

    fn result(&mut self, part: &Value) {
        let id = part.at("tool_use_id").text();
        if !matches!(part.at("is_error"), Value::Bool(true)) {
            self.lessons_written += usize::from(self.lesson_ids.contains(&id));
            match self.done_ids.get(&id) {
                Some(true) => self.proof += 1,
                Some(false) => self.unverified += 1,
                None => {}
            }
            return;
        }
        self.tool_errors += 1;
        let text = text_of(part.at("content"));
        self.denied += usize::from(text.starts_with(REFUSED));
        let guard = self.with.tool_guard.group(&text, 2);
        if guard.is_empty() {
            return;
        }
        let tool = self.with.tool_guard.group(&text, 1);
        self.plan_denied += usize::from(tool == "ExitPlanMode" && guard == "plan-standard");
        self.guards.add(&guard);
    }

    fn finish(self, prs: Value) -> Result<Value, String> {
        let mut lesson_hits = Tally::default();
        for sig in self.with.sig_hits(self.ran)? {
            lesson_hits.add(&sig);
        }
        let counts =
            |kv: &[(&str, usize)]| Value::obj(kv.iter().map(|(k, n)| (*k, count(*n))).collect());
        let mut activity = counts(&[
            ("tool_calls", self.tool_calls),
            ("edit_calls", self.edit_calls),
            ("test_runs", self.test_runs),
            ("ci_polls", self.ci_polls),
            ("api_messages", self.messages.len()),
        ]);
        activity.put("tokens", Value::Num(self.messages.values().sum()));
        let after = Value::Num(self.since_edit.values().sum());
        activity.put("tokens_after_last_edit", after);
        let compactions = [("auto", self.auto), ("manual", self.manual)];
        activity.put("compactions", counts(&compactions));
        Ok(Value::obj(vec![
            ("prs", prs),
            ("entrypoint", self.entrypoint),
            ("effort", self.effort),
            ("effort_mixed", Value::Bool(self.efforts.len() > 1)),
            (
                "corrections",
                counts(&[
                    ("interrupts", self.interrupts),
                    ("lessons_written", self.lessons_written),
                ]),
            ),
            (
                "board_done",
                counts(&[("proof", self.proof), ("unverified", self.unverified)]),
            ),
            (
                "hard_errors",
                counts(&[
                    ("api_error", self.api_error),
                    ("denied", self.denied),
                    ("tool_errors", self.tool_errors),
                ]),
            ),
            (
                "plan_gate",
                counts(&[("exits", self.plan_exits), ("denied", self.plan_denied)]),
            ),
            ("guards", self.guards.value()),
            ("lesson_hits", lesson_hits.value()),
            ("activity", activity),
            (
                "uses",
                Value::obj(vec![
                    ("subagents", self.subagents.value()),
                    ("skills", self.skills.value()),
                    ("slash", self.slash.value()),
                ]),
            ),
        ]))
    }
}

/// The parts of a message's content array that are of `kind`.
fn of_type<'v>(content: &'v Value, kind: &'v str) -> impl Iterator<Item = &'v Value> {
    let parts = content.items().iter();
    parts.filter(move |p| p.at("type").as_str() == Some(kind))
}

/// A message's text: the string it is, or its text parts, one a line.
fn text_of(content: &Value) -> String {
    if let Some(s) = content.as_str() {
        return s.to_string();
    }
    let texts = content.items().iter().map(|p| p.at("text"));
    let texts: Vec<String> = texts.filter(|t| t.truthy()).map(Value::text).collect();
    texts.join("\n")
}
