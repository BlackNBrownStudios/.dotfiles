//! `sessions preflight`: the SessionStart and UserPromptSubmit hook (Claude's settings.json, Codex's
//! hooks.json). SessionStart prints turn 1's context: holds, a signed-out gh, the compaction banner,
//! the anchor, the queue item, lessons matched to the work, plans, the other open sessions, scoped
//! commits and yesterday's unfinished phases, in priority order under one byte budget. The first
//! prompt adds the lessons, plans and hub pages it matches (`first`). Never fails a start: each
//! miss is a note on stderr and the hook exits 0.

mod anchor;
mod first;
mod holds;
mod orders;
mod sections;

use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::Command;

use agent_core::store;
use fleet_base::json::{self, Value};

/// One size budget, here and nowhere else. Past Claude Code's ~10 KB hook-output cap the whole
/// output is saved to a file and the model gets a 2 KB preview (2026-11-02: the anchor header and
/// one decisions entry), so sections go in priority order, and the first that would pass the
/// budget is left out with everything after it, named on a last line the reserve keeps room for.
/// Bytes, not characters: the emoji are 4 bytes each.
const BUDGET: usize = 9000; // mechanism: under Claude Code's ~10 KB hook-output cap
const RESERVE: usize = 400; // limit(size): room kept for the omitted line and the end marker

/// Everything one run reads, resolved once; a test builds its own.
pub(super) struct Ctx {
    pub dir: String,
    pub project: String,
    /// The repo an app inside a repo belongs to (its tracker's `repo` beside a `path`), and that path.
    pub parent: String,
    pub filter: String,
    pub lessons: PathBuf,
    pub plans: PathBuf,
    pub anchors: PathBuf,
    pub compact: PathBuf,
    pub holds: PathBuf,
    pub orders: PathBuf,
    pub daylog: PathBuf,
    pub reg: Option<project_map::Registry>,
    /// The fleet state document and its stale age, when both were found.
    pub state: Option<(PathBuf, i64)>,
    /// The shared-hooks directory: stop-session-changes.py and knowledge-hint.conf.
    pub hooks: PathBuf,
    pub build_scope: PathBuf,
    pub gh: bool,
    pub payload: Value,
    pub sid: String,
    pub source: String,
    pub item: String,
    pub now: i64,
}

pub(super) fn main(_args: &[String]) -> i32 {
    // Read only when piped, so a manual run at a terminal does not block on it.
    let raw = if std::io::stdin().is_terminal() {
        String::new()
    } else {
        fleet_base::stdin()
    };
    let payload = json::parse(&raw).unwrap_or_default();
    let prompt = payload.str_at("hook_event_name") == "UserPromptSubmit";
    let c = match Ctx::from_env(payload, !prompt) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("session-preflight: {e}");
            return 0;
        }
    };
    let out = if prompt {
        first::run(&c)
    } else {
        session_start(&c)
    };
    if let Some(o) = out {
        println!("{o}");
    }
    0
}

impl Ctx {
    fn from_env(payload: Value, start: bool) -> Result<Ctx, String> {
        let dir = fleet_base::env_set("CLAUDE_PROJECT_DIR").unwrap_or_else(|| {
            std::env::current_dir()
                .map(|d| d.display().to_string())
                .unwrap_or_default()
        });
        let local = fleet_base::checkout::local()?;
        let reg = crate::registry();
        let state = if start { fleet_state(&local) } else { None };
        let hooks = local.join("../.config/shared-hooks");
        Ok(Ctx::new(dir, reg, payload).with(|c| {
            c.state = state;
            c.build_scope = local.join("bin/build-scope");
            c.hooks = hooks;
            c.gh = fleet_base::which("gh").is_some();
        }))
    }

    /// The context of a session in `dir`, the stores at their homes.
    pub fn new(dir: String, reg: Option<project_map::Registry>, payload: Value) -> Ctx {
        let project = crate::core_cli::project::for_path(reg.as_ref(), &dir);
        let t = reg.as_ref().and_then(|r| r.tracker(&project));
        let s = |k: &str| {
            t.and_then(|t| t.get(k))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string()
        };
        let filter = s("path");
        let parent = if filter.is_empty() {
            String::new()
        } else {
            s("repo")
        };
        let source = payload.str_at("source").to_string();
        Ctx {
            sid: payload.str_at("session_id").to_string(),
            source,
            payload,
            dir,
            project,
            parent,
            filter,
            lessons: store::path("lessons"),
            plans: store::path("plans"),
            anchors: store::path("anchors"),
            compact: store::path("compact"),
            holds: store::env_dir("AGENT_HOLD_DIR", "holds"),
            orders: store::path("shepherd").join("orders.md"),
            daylog: store::path("daylog"),
            reg,
            state: None,
            hooks: PathBuf::new(),
            build_scope: PathBuf::new(),
            gh: false,
            item: fleet_base::var("AGENT_QUEUE_ITEM"),
            now: fleet_base::clock::now(),
        }
    }

    pub fn with(mut self, f: impl FnOnce(&mut Ctx)) -> Ctx {
        f(&mut self);
        self
    }

    /// The state document when it is no older than its stale age.
    pub fn fresh_state(&self) -> Option<Value> {
        let (file, age) = self.state.as_ref()?;
        let doc = json::parse(&std::fs::read_to_string(file).ok()?)?;
        let epoch = doc.at("generated_epoch").as_f64().unwrap_or(0.0) as i64;
        (self.now - epoch <= *age).then_some(doc)
    }

    pub fn lessons_file(&self, project: &str) -> PathBuf {
        self.lessons.join(format!("{project}.md"))
    }

    /// `$XDG_RUNTIME_DIR/<name>` (tmpfs, gone at reboot), None without one.
    pub fn runtime(name: &str) -> Option<PathBuf> {
        fleet_base::env_set("XDG_RUNTIME_DIR").map(|r| Path::new(&r).join(name))
    }
}

/// The state document and its stale age (`agent-core state stale-secs`); said on stderr when missing.
fn fleet_state(_local: &Path) -> Option<(PathBuf, i64)> {
    let file = agent_core::vocab::fleet_state_file();
    if !file.is_file() {
        return None;
    }
    match crate::core_cli::state::stale_secs() {
        Ok(age) if age >= 0 => Some((file, age)),
        Ok(_) => None,
        Err(e) => {
            eprintln!("{e}");
            None
        }
    }
}

/// A session id that is a plain token, safe as a file name.
pub(super) use fleet_store::queue::asks::is_id as valid_sid;

/// The hook's JSON answer for `event`.
pub(super) fn answer(event: &str, context: &str) -> String {
    Value::obj(vec![(
        "hookSpecificOutput",
        Value::obj(vec![
            ("hookEventName", json::text(event)),
            ("additionalContext", json::text(context)),
        ]),
    )])
    .to_json()
}

/// A program's stdout, empty when it fails or is missing.
pub(super) fn out_of(cmd: &mut Command) -> String {
    let (rc, out) = fleet_base::code_and_out(cmd);
    if rc == 0 {
        out
    } else {
        String::new()
    }
}

/// `text` fed to `lessons log <project> <file>`: the lessons it lists count as delivered.
pub(super) fn log_lessons(project: &str, file: &Path, text: &str) {
    let mut cmd = Command::new("lessons");
    cmd.arg("log").arg(project).arg(file);
    crate::land::gate::piped(&mut cmd, &format!("{text}\n"));
}

/// The SessionStart context; None for a /clear or a fork, which need only the build job count.
fn session_start(c: &Ctx) -> Option<String> {
    build_jobs(c);
    if matches!(c.source.as_str(), "clear" | "fork") {
        return None;
    }
    if !c.sid.is_empty() {
        // The session's first snapshot, kept across resume and compaction.
        let script = c.hooks.join("stop-session-changes.py");
        let _ = fleet_base::output(
            Command::new("python3")
                .arg(script)
                .args(["start", &c.dir, &c.sid]),
        );
    }
    let mut a = Assembly {
        text: header(c),
        omitted: Vec::new(),
    };
    let anchor = c.anchors.join(format!("{}.md", c.project));
    a.add(
        "key facts",
        &anchor.display().to_string(),
        &sections::facts(c, &anchor),
    );
    let work = sections::work(c);
    a.add(
        "queue item",
        &format!("agent-queue show {}", c.item),
        &work.task,
    );
    let lessons_file = c.lessons_file(&c.project);
    if a.add(
        "lessons digest",
        &lessons_file.display().to_string(),
        &work.lessons,
    ) {
        work.deliver(c, &lessons_file);
    }
    a.add(
        "plans",
        &format!("{}/", c.plans.join(&c.project).display()),
        anchor::plans(&anchor).trim_end(),
    );
    a.add("open sessions", "fleet-sessions", &sections::open(c));
    a.add("commits", "git log", &sections::commits(c));
    // Last, so the budget cuts it first; marked checked (shown or empty) unless the budget cut it.
    let (yesterday, mark) = sections::yesterday(c);
    if a.add("yesterday", "day-log show --date <day>", &yesterday) || yesterday.trim().is_empty() {
        if let Some(m) = mark {
            let _ = m.parent().map(std::fs::create_dir_all);
            // lossy: a missing mark only shows yesterday again next session
            let _ = std::fs::write(m, "");
        }
    }
    Some(answer("SessionStart", &a.finish()))
}

/// Sections joined under [`BUDGET`]: the first that would pass it is left out with all after it.
struct Assembly {
    text: String,
    omitted: Vec<String>,
}

impl Assembly {
    /// Whether `body` went in; an empty one adds nothing and reads as not added.
    fn add(&mut self, name: &str, at: &str, body: &str) -> bool {
        let body = body.trim_end_matches('\n');
        if body.is_empty() {
            return false;
        }
        if self.omitted.is_empty() && self.text.len() + body.len() + 2 + RESERVE <= BUDGET {
            self.text.push_str("\n\n");
            self.text.push_str(body);
            return true;
        }
        self.omitted.push(format!("{name} ({at})"));
        false
    }

    fn finish(mut self) -> String {
        if !self.omitted.is_empty() {
            self.text.push_str(&format!(
                "\n\n+ omitted to fit the {BUDGET} B turn-1 budget: {}",
                self.omitted.join(", ")
            ));
        }
        self.text.push_str("\n===");
        self.text
    }
}

/// This host's cargo job count (`build-scope --jobs`) written to the file Claude Code
/// sources before each Bash command; a count already set wins. Why: at cargo's default, a job per
/// CPU, the overlapping builds of about 9 sessions paged NodeLoadHigh (2026-12-21, ar-11107).
fn build_jobs(c: &Ctx) {
    let Some(env_file) = fleet_base::env_set("CLAUDE_ENV_FILE") else {
        return;
    };
    let set = std::fs::read_to_string(&env_file)
        .is_ok_and(|t| t.lines().any(|l| l.starts_with("export CARGO_BUILD_JOBS=")));
    if fleet_base::env_set("CARGO_BUILD_JOBS").is_some() || set {
        return;
    }
    let jobs = out_of(Command::new(&c.build_scope).arg("--jobs"))
        .trim()
        .to_string();
    if jobs.is_empty() {
        eprintln!(
            "session-preflight: no build job count from {}, so cargo runs at its default here",
            c.build_scope.display()
        );
        return;
    }
    let line = format!("export CARGO_BUILD_JOBS={jobs}\n");
    let env_file = std::path::Path::new(&env_file);
    agent_core::files::report_write(env_file, agent_core::files::append(env_file, line));
}

/// The title line, the holds that bind this session, the fleet orders in force, a signed-out gh and the compaction banner.
fn header(c: &Ctx) -> String {
    let mut h = format!("=== Session Preflight: {} ===\n", c.project);
    h.push_str(&holds::block(c));
    h.push_str(&orders::block(c));
    h.push_str(&sections::gh_signed_out(c));
    if c.source == "compact" {
        h.push_str(&sections::compacted(c));
    }
    h.trim_end_matches('\n').to_string()
}

#[cfg(test)]
mod tests;
