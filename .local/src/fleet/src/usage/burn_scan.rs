//! Transcript counters shared by burn and fleet-cost, serialized as the peer scan's schema.
use super::burn_lanes::LaneScan;
use super::requests::{Parts, Requests};
use fleet_base::json::{self, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
/// The peer shard schema; 2 added lanes, 3 an h2c row's fleet flag in place of its first prompt's
/// head, so a peer on an older one is named unread, never merged without them.
pub(super) const SCHEMA: f64 = 3.0; // mechanism: the shard format version a peer and this burn must share
pub(super) const COUNTERS: &[&str] = &[
    "kind",
    "model",
    "trigger",
    "idle_wakes",
    "mix",
    "session",
    "lanes",
];
pub(super) const SUMS: &[&str] = &["every_unrecorded", "wait_calls", "wait_ctx", "compactions"];
type Counter = BTreeMap<String, f64>;
type Table = BTreeMap<String, Counter>;
const EDIT_CONF: &str = include_str!("../../../../../.config/agent-panel/edit-tools.conf");
const TIME_CONF: &str = include_str!("../../../../../.config/agent-panel/time-use.conf");
fn count(c: &mut Counter, key: &str, n: f64) {
    *c.entry(key.to_string()).or_default() += n;
}
fn cell(t: &mut Table, row: &str, key: &str, n: f64) {
    count(t.entry(row.to_string()).or_default(), key, n);
}
fn counts(c: Counter) -> Value {
    Value::Obj(c.into_iter().map(|(k, v)| (k, Value::Num(v))).collect())
}
fn table(t: Table) -> Value {
    Value::Obj(t.into_iter().map(|(k, v)| (k, counts(v))).collect())
}
fn string(v: &Value, key: &str) -> String {
    v.at(key).as_str().unwrap_or("").to_string()
}
fn yes(v: &Value, key: &str) -> bool {
    matches!(v.at(key), Value::Bool(true))
}
/// A transcript/window ISO timestamp: date-only and unzoned times use the local zone.
pub fn timestamp(s: &str) -> Option<f64> {
    let normalized = if s.len() == 10 {
        format!("{s}T00:00:00")
    } else {
        s.to_string()
    };
    let civil = normalized.get(..19)?;
    let bytes = civil.as_bytes();
    if !civil.is_ascii()
        || ![4, 7].iter().all(|&i| bytes[i] == b'-')
        || ![13, 16].iter().all(|&i| bytes[i] == b':')
        || !(0..19)
            .filter(|i| ![4, 7, 10, 13, 16].contains(i))
            .all(|i| bytes[i].is_ascii_digit())
        || !matches!(bytes[10], b'T' | b' ')
    {
        return None;
    }
    let civil = format!("{}T{}", &civil[..10], &civil[11..]);
    let check = fleet_base::clock::iso_epoch(&format!("{civil}Z"))?;
    if fleet_base::clock::utc_iso(check)[..19] != civil || civil.starts_with("0000-") {
        return None;
    }
    let mut zone = normalized.get(19..)?;
    let mut fraction = 0.0;
    if let Some(rest) = zone.strip_prefix('.').or_else(|| zone.strip_prefix(',')) {
        let end = rest
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len());
        if end == 0 {
            return None;
        }
        fraction = format!("0.{}", &rest[..end.min(6)]).parse::<f64>().ok()?;
        zone = &rest[end..];
    }
    if zone.starts_with(['+', '-']) {
        let digits = zone[1..].replace(':', "");
        if digits.len() != 4 || !digits.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        if digits[..2].parse::<u32>().ok()? > 23 || digits[2..].parse::<u32>().ok()? > 59 {
            return None;
        }
    }
    Some(fleet_base::clock::iso_epoch(&format!("{civil}{zone}"))? as f64 + fraction)
}
fn timestamp_epoch(v: &Value) -> Option<f64> {
    timestamp(v.as_str()?)
}
/// A subagent transcript belongs to the directory immediately before `subagents`.
pub fn session_of(path: &Path) -> String {
    let parts: Vec<_> = path.components().collect();
    if let Some(i) = parts.iter().position(|p| p.as_os_str() == "subagents") {
        if i > 0 {
            return parts[i - 1].as_os_str().to_string_lossy().into_owned();
        }
    }
    path.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}
fn user_text(d: &Value) -> Option<String> {
    let c = d.at("message").at("content");
    match c {
        Value::Str(s) => Some(s.clone()),
        Value::Arr(a)
            if !a
                .iter()
                .any(|b| b.at("type").as_str() == Some("tool_result")) =>
        {
            Some(
                a.iter()
                    .filter(|b| b.at("type").as_str() == Some("text"))
                    .map(|b| b.at("text").as_str().unwrap_or(""))
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
        }
        _ => None,
    }
}
fn typed_command(text: &str) -> bool {
    let Some(body) = text
        .strip_prefix("<command-name>")
        .or_else(|| text.strip_prefix("<command-message>"))
    else {
        return false;
    };
    let body = body
        .split_once("<command-name>")
        .map_or(body, |(_, name)| name);
    body.split_once("</command-name>").is_some_and(|(name, _)| {
        !name.is_empty() && !name.chars().any(|c| c == '<' || c.is_whitespace())
    })
}
fn human_prompt(d: &Value, text: &str) -> bool {
    let interactive = match d.at("turnOrigin").as_str() {
        Some(origin) => origin == "human",
        None => d.at("entrypoint").as_str() != Some("sdk-cli") && !yes(d, "isMeta"),
    };
    let s = text.trim_start();
    let command = typed_command(s);
    interactive
        && !yes(d, "isMeta")
        && (!s.starts_with('<') || command || s.starts_with("<pasted_content"))
        && !agent_core::prefixes::harness_text(s)
        && !text
            .lines()
            .any(|line| agent_core::prefixes::typed_kind(line) == Some("resume"))
}
#[derive(Default)]
struct ToCompact {
    prompts: usize,
    responses: usize,
    boundary: Option<f64>,
    continued: bool,
    fleet: Option<bool>,
    mids: BTreeSet<String>,
}
/// A session the fleet started, read from its whole first prompt: headless, a runner or /one-shot
/// command, or a brief with a task line of typed-prefixes.conf at column 0 anywhere in it outside a
/// pasted block (a verify brief opens with its task and types that line further down, ar-11886).
fn fleet_started(entry: Option<&str>, first: &str) -> bool {
    let command = first
        .trim_start()
        .strip_prefix("<command-message>")
        .and_then(|s| {
            s.split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_' && c != ':')
                .next()
        })
        .unwrap_or("");
    // a line the human pasted is theirs, never the brief's task line
    let mut pasted = false;
    let task = first.lines().any(|line| {
        let open = pasted || line.starts_with("<pasted_content");
        pasted = open && !line.contains("</pasted_content");
        !open
            && !line.starts_with(char::is_whitespace)
            && agent_core::prefixes::typed_kind(line) == Some("task")
    });
    entry == Some("sdk-cli")
        || matches!(command, "fleet-lead" | "fleet-overseer" | "one-shot")
        || task
}
impl ToCompact {
    fn see(&mut self, d: &Value) {
        let kind = d.at("type").as_str().unwrap_or("");
        let text = user_text(d);
        if self.fleet.is_none() && kind == "user" && !yes(d, "isMeta") {
            if let Some(first) = text.as_deref().filter(|s| !s.is_empty()) {
                self.fleet = Some(fleet_started(d.at("entrypoint").as_str(), first));
            }
        }
        if self.boundary.is_some() || yes(d, "isSidechain") {
            return;
        }
        if kind == "system" && d.at("subtype").as_str() == Some("compact_boundary") {
            self.boundary = Some(timestamp_epoch(d.at("timestamp")).unwrap_or(0.0));
        } else if kind == "user" {
            if let Some(text) = text {
                if self.prompts == 0
                    && text
                        .chars()
                        .take(80)
                        .collect::<String>()
                        .trim_start()
                        .starts_with("This session is being continued")
                {
                    self.continued = true;
                } else if human_prompt(d, &text) {
                    self.prompts += 1;
                }
            }
        } else if kind == "assistant" {
            let mid = message_id(d);
            if !mid.is_empty() && self.mids.insert(mid) {
                let m = d.at("message");
                let u = m.at("usage");
                if m.at("model").as_str() != Some("<synthetic>")
                    && u.at("input_tokens").f()
                        + u.at("cache_creation_input_tokens").f()
                        + u.at("cache_read_input_tokens").f()
                        != 0.0
                {
                    self.responses += 1;
                }
            }
        }
    }
    fn json(self) -> Value {
        Value::Arr(vec![
            json::count(self.prompts),
            json::count(self.responses),
            self.boundary.map_or(Value::Null, Value::Num),
            Value::Bool(self.continued),
            Value::Bool(self.fleet.unwrap_or(false)),
        ])
    }
}
fn message_id(d: &Value) -> String {
    let mid = string(d.at("message"), "id");
    if mid.is_empty() {
        string(d, "requestId")
    } else {
        mid
    }
}
pub(super) fn without_reminders(text: &str) -> String {
    let mut rest = text;
    let mut out = String::new();
    while let Some((before, body)) = rest.split_once("<system-reminder>") {
        let Some((_, after)) = body.split_once("</system-reminder>") else {
            break;
        };
        out.push_str(before);
        rest = after;
    }
    out.push_str(rest);
    out
}
fn trigger(d: &Value) -> &'static str {
    if d.at("message")
        .at("content")
        .items()
        .iter()
        .any(|b| b.at("type").as_str() == Some("tool_result"))
    {
        return "tool-result";
    }
    let text = user_text(d).unwrap_or_default();
    let t = text.trim_start();
    if t.contains("<task-notification>") {
        "background-task"
    } else if t.starts_with("Another Claude session sent a message") {
        "peer-message"
    } else if yes(d, "isCompactSummary") {
        "compaction"
    } else if t.starts_with("Stop hook") {
        "stop-hook"
    } else if t.contains("<command-message>") {
        "command"
    } else if yes(d, "isMeta")
        || t.starts_with("Base directory for this skill")
        || without_reminders(t).trim().is_empty()
    {
        "meta"
    } else {
        "human"
    }
}
use fleet_base::ere::word_char as word;
fn boundary_words<'a>(s: &'a str, needle: &'a str) -> impl Iterator<Item = &'a str> {
    s.match_indices(needle).filter_map(move |(at, _)| {
        let before = s[..at].chars().next_back();
        let rest = &s[at + needle.len()..];
        (before.is_none_or(|c| !word(c)) && rest.chars().next().is_none_or(|c| !word(c)))
            .then_some(rest)
    })
}
fn plain_wait(s: &str) -> bool {
    let sleep = s.match_indices("sleep").any(|(at, _)| {
        let before = s[..at].chars().next_back();
        let rest = &s[at + 5..];
        before.is_none_or(|c| c.is_whitespace() || ";&|(".contains(c))
            && rest.starts_with(char::is_whitespace)
            && rest.trim_start().starts_with(|c: char| c.is_ascii_digit())
    });
    let until = boundary_words(s, "until").any(|rest| {
        rest.lines()
            .next()
            .unwrap_or("")
            .split(';')
            .skip(1)
            .any(|p| {
                p.trim_start()
                    .strip_prefix("do")
                    .is_some_and(|r| r.chars().next().is_none_or(|c| !word(c)))
            })
    });
    sleep
        || until
        || s.split("/tasks/").skip(1).any(|r| {
            r.split(|c: char| c.is_whitespace() || c == '\'' || c == '"')
                .next()
                .unwrap_or("")
                .contains(".output")
        })
}
fn writes_command(s: &str) -> bool {
    let runs = |program: &str, verbs: &[&str]| {
        boundary_words(s, program).any(|rest| {
            rest.starts_with(char::is_whitespace)
                && verbs.iter().any(|v| {
                    rest.trim_start()
                        .strip_prefix(v)
                        .is_some_and(|r| r.chars().next().is_none_or(|c| !word(c)))
                })
        })
    };
    runs("git", &["commit", "push", "merge"])
        || boundary_words(s, "gh").any(|r| {
            r.starts_with(char::is_whitespace)
                && r.trim_start().strip_prefix("pr").is_some_and(|r| {
                    r.starts_with(char::is_whitespace)
                        && ["create", "merge", "edit", "comment"].iter().any(|v| {
                            r.trim_start()
                                .strip_prefix(v)
                                .is_some_and(|r| r.chars().next().is_none_or(|c| !word(c)))
                        })
                })
        })
        || boundary_words(s, "agent-land").next().is_some()
}
struct Classifier {
    edits: BTreeSet<String>,
    time: agent_core::transcript::Commands,
}
impl Classifier {
    fn load() -> Result<Self, String> {
        let read = |var: &str, fallback: &str| -> Result<String, String> {
            match std::env::var(var).ok().filter(|s| !s.is_empty()) {
                Some(p) => std::fs::read_to_string(&p).map_err(|e| format!("{p}: {e}")),
                None => Ok(fallback.to_string()),
            }
        };
        let edits = read("EDIT_TOOLS_CONF", EDIT_CONF)?;
        let time = read("TIME_USE_CONF", TIME_CONF).unwrap_or_default();
        if !time
            .lines()
            .any(|l| ["gate", "test", "build"].contains(&l.split_whitespace().next().unwrap_or("")))
        {
            eprintln!("agent-usage-burn: no gate or test line in time-use.conf; every command counts as jobs");
        }
        Ok(Self {
            edits: edits
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .map(String::from)
                .collect(),
            time: agent_core::transcript::Commands::of(&time),
        })
    }
    fn call(&self, b: &Value, cwd: &str) -> &'static str {
        let inp = b.at("input");
        let command = inp.at("command").as_str().unwrap_or("");
        let probe = if command.is_empty() {
            inp.at("file_path").as_str().unwrap_or("")
        } else {
            command
        };
        if plain_wait(probe) {
            return "wait";
        }
        let name = b.at("name").as_str().unwrap_or("");
        if self.edits.contains(name) || (name == "Bash" && writes_command(probe)) {
            return "write";
        }
        if self.time.class(command, Some(cwd)) == "gate" {
            "wait"
        } else {
            "investigate"
        }
    }
}
#[derive(Default)]
struct Acc {
    tables: BTreeMap<&'static str, Table>,
    sums: Counter,
    first_ctx: Vec<Value>,
    every_kind: Counter,
    first_parts: Parts,
    every_parts: Parts,
    meta: BTreeMap<String, Value>,
    kind_files: BTreeMap<String, BTreeSet<String>>,
    tok: BTreeMap<(String, String), Counter>,
    h2c: BTreeMap<String, ToCompact>,
}
impl Acc {
    fn bump(&mut self, table: &'static str, row: &str, key: &str, n: f64) {
        cell(self.tables.entry(table).or_default(), row, key, n);
    }
    fn json(mut self) -> Value {
        let mut out = Value::obj(vec![("schema", Value::Num(SCHEMA))]);
        for &key in COUNTERS {
            out.put(key, table(self.tables.remove(key).unwrap_or_default()));
        }
        for &key in SUMS {
            out.put(key, Value::Num(self.sums.get(key).copied().unwrap_or(0.0)));
        }
        out.put("first_ctx", Value::Arr(self.first_ctx));
        out.put("every_kind", counts(self.every_kind));
        out.put("first_parts", self.first_parts.json());
        out.put("every_parts", self.every_parts.json());
        let h2c = self
            .h2c
            .into_iter()
            .filter(|(p, _)| {
                !p.contains("/subagents/") && self.meta.contains_key(&session_of(Path::new(p)))
            })
            .map(|(p, c)| (p, c.json()))
            .collect();
        out.put("meta", Value::Obj(self.meta.into_iter().collect()));
        out.put(
            "kind_files",
            Value::Obj(
                self.kind_files
                    .into_iter()
                    .map(|(k, v)| (k, Value::Arr(v.into_iter().map(Value::Str).collect())))
                    .collect(),
            ),
        );
        out.put(
            "tok",
            Value::Arr(
                self.tok
                    .into_iter()
                    .map(|((sid, model), c)| {
                        Value::Arr(vec![Value::Str(sid), Value::Str(model), counts(c)])
                    })
                    .collect(),
            ),
        );
        out.put("h2c", Value::Obj(h2c));
        out
    }
}
struct FileScan {
    sid: String,
    path: String,
    first: Option<Value>,
    seen: BTreeSet<String>,
    last_t: Option<f64>,
    pending: &'static str,
    after_compact: bool,
    seq: usize,
    ctx: Counter,
    wait: BTreeSet<String>,
    tools: BTreeMap<String, BTreeSet<&'static str>>,
    compact: ToCompact,
}
impl FileScan {
    fn new(path: &Path) -> Self {
        Self {
            sid: session_of(path),
            path: path.to_string_lossy().into_owned(),
            first: None,
            seen: BTreeSet::new(),
            last_t: None,
            pending: "human",
            after_compact: false,
            seq: 0,
            ctx: Counter::new(),
            wait: BTreeSet::new(),
            tools: BTreeMap::new(),
            compact: ToCompact::default(),
        }
    }
    fn kind(&self) -> &'static str {
        let first = self.first.as_ref().unwrap_or(&Value::Null);
        if self.path.contains("/subagents/") {
            "subagent"
        } else if first.at("entrypoint").as_str() == Some("sdk-cli") {
            "headless"
        } else if first
            .at("cwd")
            .as_str()
            .unwrap_or("")
            .contains("/.worktrees/")
        {
            "worktree"
        } else {
            "interactive"
        }
    }
    fn line(
        &mut self,
        d: &Value,
        window: (f64, f64),
        acc: &mut Acc,
        class: &Classifier,
        requests: &mut Requests,
    ) {
        self.compact.see(d);
        let t = d.at("type").as_str().unwrap_or("");
        if self.first.is_none() && matches!(t, "user" | "assistant") {
            self.first = Some(d.clone());
        }
        if matches!(t, "api-request-shape" | "api-request-blob" | "api-request") {
            requests.read(d);
        } else if t == "system" && string(d, "subtype").contains("compact") {
            self.after_compact = true;
            let stamp = timestamp_epoch(d.at("timestamp")).unwrap_or(0.0);
            let n = if window.0 <= stamp && stamp < window.1 {
                1.0
            } else {
                0.0
            };
            count(&mut acc.sums, "compactions", n);
            acc.bump("session", &self.sid, "compactions", n);
        } else if t == "user" {
            self.pending = trigger(d);
        } else if t == "assistant" {
            self.assistant(d, window, acc, class, requests);
        }
    }
    fn assistant(
        &mut self,
        d: &Value,
        window: (f64, f64),
        acc: &mut Acc,
        class: &Classifier,
        requests: &Requests,
    ) {
        let m = d.at("message");
        let now = timestamp_epoch(d.at("timestamp"));
        let in_window = now.is_some_and(|t| window.0 <= t && t < window.1);
        let mid = message_id(d);
        if in_window {
            for b in m
                .at("content")
                .items()
                .iter()
                .filter(|b| b.at("type").as_str() == Some("tool_use"))
            {
                let c = class.call(b, d.at("cwd").as_str().unwrap_or(""));
                if c == "wait" {
                    count(&mut acc.sums, "wait_calls", 1.0);
                    self.wait.insert(mid.clone());
                }
                self.tools.entry(mid.clone()).or_default().insert(c);
            }
        }
        if mid.is_empty() || !self.seen.insert(mid.clone()) {
            return;
        }
        let u = m.at("usage");
        if u.len() == 0.0 {
            return;
        }
        let gap = now
            .zip(self.last_t)
            .filter(|(n, p)| *n != 0.0 && *p != 0.0)
            .map(|(n, p)| n - p);
        if now.is_some_and(|n| n != 0.0) {
            self.last_t = now;
        }
        let model = m
            .at("model")
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("?");
        self.seq += usize::from(model != "<synthetic>");
        if !in_window || model == "<synthetic>" {
            self.after_compact = false;
            return;
        }
        self.response(d, &mid, model, gap, acc, requests);
    }
    fn response(
        &mut self,
        d: &Value,
        mid: &str,
        model: &str,
        gap: Option<f64>,
        acc: &mut Acc,
        requests: &Requests,
    ) {
        let kind = self.kind();
        let sub = kind == "subagent";
        acc.bump(
            "session",
            &self.sid,
            &format!("{}:{model}", if sub { "s" } else { "m" }),
            1.0,
        );
        if sub {
            acc.bump("session", &self.sid, "subagent_turns", 1.0);
        } else {
            let first = self.first.as_ref().unwrap_or(&Value::Null);
            acc.meta.entry(self.sid.clone()).or_insert_with(|| {
                Value::Arr(vec![
                    Value::Str(kind.into()),
                    Value::Str(string(first, "cwd")),
                    timestamp_epoch(first.at("timestamp"))
                        .filter(|n| *n != 0.0)
                        .or_else(|| timestamp_epoch(d.at("timestamp")))
                        .map_or(Value::Null, Value::Num),
                ])
            });
        }
        let (ctx, cw) = self.tokens(d, model, kind, acc);
        self.ctx.insert(mid.to_string(), ctx);
        let req = requests.parts(d.at("requestRef").as_str().unwrap_or(""));
        if let Some((parts, tools)) = &req {
            acc.every_parts.add(ctx as u64, parts, tools);
            count(&mut acc.every_kind, kind, 1.0);
        } else {
            count(&mut acc.sums, "every_unrecorded", 1.0);
        }
        if self.first_or_wake(ctx, cw, gap, sub, acc) {
            if let Some((parts, tools)) = req {
                acc.first_parts.add(ctx as u64, &parts, &tools);
            }
        }
        acc.bump("trigger", self.pending, "turns", 1.0);
        acc.bump("trigger", self.pending, "context", ctx);
        self.after_compact = false;
    }
    fn tokens(&self, d: &Value, model: &str, kind: &str, acc: &mut Acc) -> (f64, f64) {
        let u = d.at("message").at("usage");
        let tokens = [
            ("input", u.at("input_tokens").f()),
            ("output", u.at("output_tokens").f()),
            ("cache_write", u.at("cache_creation_input_tokens").f()),
            ("cache_read", u.at("cache_read_input_tokens").f()),
        ];
        let ctx = tokens[0].1 + tokens[2].1 + tokens[3].1;
        for (table, row) in [("kind", kind), ("model", model)] {
            acc.bump(table, row, "turns", 1.0);
            for (key, n) in tokens {
                acc.bump(table, row, key, n);
            }
        }
        let per = acc
            .tok
            .entry((self.sid.clone(), model.to_string()))
            .or_default();
        for (key, n) in tokens {
            count(per, key, n);
        }
        acc.kind_files
            .entry(kind.to_string())
            .or_default()
            .insert(self.path.clone());
        acc.bump("session", &self.sid, "turns", 1.0);
        acc.bump("session", &self.sid, "context", ctx);
        if kind == "subagent" {
            acc.bump("session", &self.sid, "subagent_context", ctx);
        }
        (ctx, tokens[2].1)
    }
    /// A main thread's first response records its context (true); a later one after an idle gap
    /// past the 1h cache TTL, not just after a compaction, counts as a wake by its trigger.
    fn first_or_wake(
        &mut self,
        ctx: f64,
        cw: f64,
        gap: Option<f64>,
        sub: bool,
        acc: &mut Acc,
    ) -> bool {
        if self.seq == 1 && !sub {
            acc.first_ctx.push(Value::Num(ctx));
            acc.tables
                .entry("session")
                .or_default()
                .entry(self.sid.clone())
                .or_default()
                .insert("first_turn_context".into(), ctx);
            return true;
        }
        if !self.after_compact && gap.is_some_and(|s| s > 3600.0) {
            acc.bump("idle_wakes", self.pending, "wakes", 1.0);
            acc.bump("idle_wakes", self.pending, "cache_write", cw);
        }
        false
    }
    fn finish(self, acc: &mut Acc) {
        let wait = self
            .wait
            .iter()
            .map(|mid| self.ctx.get(mid).copied().unwrap_or(0.0))
            .sum();
        count(&mut acc.sums, "wait_ctx", wait);
        acc.bump("session", &self.sid, "wait_context", wait);
        for (mid, ctx) in self.ctx {
            let tools = self.tools.get(&mid);
            let class = if tools.is_none_or(BTreeSet::is_empty) {
                "reply"
            } else if tools.is_some_and(|t| t.contains("write")) {
                "write"
            } else if tools.is_some_and(|t| t.contains("wait")) {
                "wait"
            } else {
                "investigate"
            };
            acc.bump("mix", class, "turns", 1.0);
            acc.bump("mix", class, "context", ctx);
            acc.bump("session", &self.sid, class, 1.0);
        }
        acc.h2c.insert(self.path, self.compact);
    }
}
fn transcripts(root: &Path, start: f64, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for e in entries.flatten() {
        if e.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let p = e.path();
        if p.is_dir() {
            transcripts(&p, start, out);
        } else if p.extension().is_some_and(|x| x == "jsonl")
            && e.metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .is_some_and(|t| t.as_secs_f64() >= start)
        {
            out.push(p);
        }
    }
}
/// Scan every transcript touched since `start`; each file is streamed and malformed records are skipped.
pub fn scan(root: &Path, start: f64, end: f64) -> Result<Value, String> {
    let class = Classifier::load()?;
    let mut acc = Acc::default();
    let mut paths = Vec::new();
    let mut requests = Requests::default();
    transcripts(root, start, &mut paths);
    paths.sort();
    for p in paths {
        acc.tables
            .entry("session")
            .or_default()
            .entry(session_of(&p))
            .or_default();
        let Ok(f) = std::fs::File::open(&p) else {
            continue;
        };
        requests.reset();
        let mut state = FileScan::new(&p);
        let mut lanes = LaneScan::new(&state.path, (start, end));
        for line in BufReader::new(f).split(b'\n').map_while(Result::ok) {
            if let Some(d) = json::parse(&String::from_utf8_lossy(&line)) {
                lanes.see(&d, acc.tables.entry("lanes").or_default());
                state.line(&d, (start, end), &mut acc, &class, &mut requests);
            }
        }
        state.finish(&mut acc);
    }
    Ok(acc.json())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    fn classifier() -> Classifier {
        Classifier {
            edits: EDIT_CONF
                .lines()
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .map(String::from)
                .collect(),
            time: agent_core::transcript::Commands::of(TIME_CONF),
        }
    }
    fn tool(name: &str, command: &str) -> Value {
        Value::obj(vec![
            ("name", Value::Str(name.into())),
            (
                "input",
                Value::obj(vec![("command", Value::Str(command.into()))]),
            ),
        ])
    }
    #[test]
    fn transcript_times_keep_local_dates_space_separators_and_fractional_seconds() {
        let local = fleet_base::clock::iso_epoch("2026-01-01T00:00:00").unwrap() as f64;
        assert_eq!(timestamp("2026-01-01"), Some(local));
        assert_eq!(timestamp("2026-01-01T00:00:00"), Some(local));
        assert_eq!(timestamp("2026-01-01 00:00:00.25"), Some(local + 0.25));
        let utc = fleet_base::clock::iso_epoch("2026-01-01T00:00:00Z").unwrap() as f64;
        assert_eq!(timestamp("2026-01-01 00:00:00.25Z"), Some(utc + 0.25));
        assert_eq!(timestamp("2026-01-01T00:00:00,25+00:00"), Some(utc + 0.25));
        assert_eq!(
            timestamp("2026-01-01T00:00:00.1234569Z"),
            Some(utc + 0.123456)
        );
        for bad in [
            "",
            "soon",
            "2026-01-01T00:00:00.Z",
            "2026-02-30",
            "2026-01-01T25:00:00Z",
            "2026-01-01T00:00:00+25:00",
            "2026-01-01T00:00:00+00:60",
            "0000-01-01",
        ] {
            assert_eq!(timestamp(bad), None, "{bad}");
        }
    }
    #[test]
    fn only_a_nonempty_command_word_counts_as_a_typed_slash_command() {
        for text in [
            "<command-name>/review</command-name>",
            "<command-message>review</command-message>\n<command-name>/review</command-name>",
        ] {
            assert!(typed_command(text), "{text}");
        }
        for text in [
            "<command-name></command-name>",
            "<command-name> </command-name>",
            "<command-message>rigor</command-message>",
            "<command-name>one two</command-name>",
        ] {
            assert!(!typed_command(text), "{text}");
        }
    }
    #[test]
    fn gates_wait_edits_write_tests_investigate_and_quoted_prose_is_not_a_gate() {
        let c = classifier();
        for (want, command) in [
            ("wait", "gh run watch 1 --exit-status"),
            ("wait", "gh-run-wait 42 checks"),
            ("write", "agent-land 12 --item x"),
            ("wait", "sleep 30"),
            ("investigate", "scripts/test/run.sh Foo"),
            ("investigate", "rg -n 'gh run watch' docs"),
        ] {
            assert_eq!(c.call(&tool("Bash", command), ""), want, "{command}");
        }
        assert_eq!(
            c.edits.iter().map(String::as_str).collect::<Vec<_>>(),
            ["Edit", "MultiEdit", "NotebookEdit", "Write"]
        );
        for name in &c.edits {
            assert_eq!(c.call(&tool(name, ""), ""), "write");
        }
    }
    #[test]
    fn wrappers_are_read_by_their_commands_and_plain_echoes_do_not_count() {
        let dir = Scratch::new("burn-wrappers");
        write(
            &dir.0.join("Logs/gate-land.sh"),
            "#!/bin/bash\n# not gh run view here\nset -e\nscripts/test/suite.sh --pr 1\n",
        );
        write(
            &dir.0.join("Logs/plain.sh"),
            "sleep 600\necho 'agent-land 1'\n",
        );
        write(&dir.0.join("Logs/test.sh"), "cd x && bats tests/unit\n");
        let c = classifier();
        let cwd = dir.0.to_str().unwrap();
        for (want, command) in [
            ("wait", "bash Logs/gate-land.sh; echo exit=$?"),
            ("wait", "./Logs/gate-land.sh"),
            ("wait", "bash Logs/test.sh; bash Logs/gate-land.sh"),
            ("investigate", "bash Logs/test.sh"),
            ("investigate", "bash Logs/plain.sh"),
            ("investigate", "bash Logs/gone.sh"),
            ("investigate", "echo Logs/gate-land.sh"),
        ] {
            assert_eq!(c.call(&tool("Bash", command), cwd), want, "{command}");
        }
        assert_eq!(
            c.call(&tool("Bash", "bash Logs/gate-land.sh"), ""),
            "investigate"
        );
    }
    #[test]
    fn waits_and_writes_follow_command_boundaries() {
        for s in [
            "sleep 3",
            "x; sleep 1",
            "until x; do y; done",
            "cat /tmp/tasks/a.output",
        ] {
            assert!(plain_wait(s), "{s}");
        }
        for s in ["asleep 3", "sleeping 3", "until_done", "git status"] {
            assert!(!plain_wait(s), "{s}");
        }
        for s in ["git commit -m x", "env gh pr create", "agent-land 3"] {
            assert!(writes_command(s), "{s}");
        }
        for s in ["git committed", "gh pr list", "anagent-land"] {
            assert!(!writes_command(s), "{s}");
        }
    }
    #[test]
    fn streamed_tools_count_after_usage_and_first_response_stays_outside_window() {
        let dir = Scratch::new("burn-scan");
        let p = dir.0.join("s.jsonl");
        write(&p, concat!(
            "{\"type\":\"user\",\"timestamp\":\"2026-01-01T00:00:00Z\",\"message\":{\"content\":\"hello\"}}\n",
            "{\"type\":\"assistant\",\"timestamp\":\"2026-01-01T00:01:00Z\",\"message\":{\"id\":\"a\",\"model\":\"m\",\"usage\":{\"input_tokens\":10}}}\n",
            "{\"type\":\"assistant\",\"timestamp\":\"2026-01-01T01:02:00Z\",\"message\":{\"id\":\"b\",\"model\":\"m\",\"usage\":{\"input_tokens\":20}}}\n",
            "{\"type\":\"assistant\",\"timestamp\":\"2026-01-01T01:02:00Z\",\"message\":{\"id\":\"b\",\"model\":\"m\",\"content\":[{\"type\":\"tool_use\",\"name\":\"Bash\",\"input\":{\"command\":\"sleep 1\"}}]}}\n"));
        let start = fleet_base::clock::stamp_epoch("2026-01-01T01:00:00Z").unwrap() as f64;
        let a = scan(&dir.0, start, start + 3600.0).unwrap();
        assert_eq!(a.at("session").at("s").at("turns").f(), 1.0);
        assert_eq!(a.at("wait_ctx").f(), 20.0);
        assert_eq!(a.at("first_ctx").items().len(), 0);
        assert_eq!(a.at("idle_wakes").at("human").at("wakes").f(), 1.0);
        assert_eq!(a.at("lanes").at("m ? main").at("cw_replies:start").f(), 0.0);
        assert_eq!(
            a.at("lanes")
                .at("m ? main")
                .at("cw_replies:idle_expiry")
                .f(),
            1.0
        );
        assert_eq!(a.at("lanes").at("m ? main").at("cw_replies:tail").f(), 0.0);
        assert_eq!(
            scan(&dir.0, start + 7200.0, start + 10800.0)
                .unwrap()
                .at("kind"),
            &Value::Obj(vec![])
        );
    }
    #[test]
    fn compaction_counter_excludes_sidechains_repeats_and_harness_prompts() {
        let mut c = ToCompact::default();
        for line in [
            r#"{"type":"user","message":{"content":"hello"}}"#,
            r#"{"type":"user","turnOrigin":"peer","message":{"content":"go"}}"#,
            r#"{"type":"assistant","message":{"id":"a","usage":{"input_tokens":1}}}"#,
            r#"{"type":"assistant","message":{"id":"a","usage":{"input_tokens":1}}}"#,
            r#"{"type":"system","subtype":"compact_boundary","timestamp":"2026-01-01T00:00:00Z"}"#,
            r#"{"type":"user","message":{"content":"after"}}"#,
        ] {
            c.see(&json::parse(line).unwrap());
        }
        assert_eq!((c.prompts, c.responses), (1, 1));
        assert!(c.boundary.is_some());
    }
    #[test]
    fn a_brief_with_its_task_line_past_the_head_reads_fleet_started() {
        let head = "x".repeat(300);
        let brief = format!("Verify epic ar-1 on p: \"{head}\"\n\nThis is agent-queue item verify-ar-1-4, a verify row.");
        let mut c = ToCompact::default();
        c.see(&Value::obj(vec![
            ("type", Value::Str("user".into())),
            ("message", Value::obj(vec![("content", Value::Str(brief))])),
        ]));
        assert_eq!(c.json().items()[4], Value::Bool(true));
        let mut hand = ToCompact::default();
        hand.see(&json::parse(r#"{"type":"user","message":{"content":"why is the hub red?\n  This is agent-queue item pasted indented"}}"#).unwrap());
        assert_eq!(hand.json().items()[4], Value::Bool(false));
        let mut paste = ToCompact::default();
        paste.see(&json::parse(r#"{"type":"user","message":{"content":"<pasted_content id=\"a1\">\nThis is agent-queue item ar-1\n</pasted_content id=\"a1\">\nwhy did this stall?"}}"#).unwrap());
        assert_eq!(paste.json().items()[4], Value::Bool(false));
    }
    #[test]
    fn a_prompt_that_opens_with_a_paste_is_the_humans() {
        let mut c = ToCompact::default();
        for line in [
            r#"{"type":"user","message":{"content":"<pasted_content id=\"a1\">log</pasted_content id=\"a1\"> why?"}}"#,
            r#"{"type":"user","message":{"content":"<task-notification>done</task-notification>"}}"#,
        ] {
            c.see(&json::parse(line).unwrap());
        }
        assert_eq!(c.prompts, 1);
    }
}
