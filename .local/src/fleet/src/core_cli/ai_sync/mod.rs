//! `agent-core ai-sync run`: the one writer of the shared AI config the non-Claude tools read.
//! Claude's own files are stow links and never written here. Three parts, each run on its own so one
//! that fails leaves the others done; the verb exits 1 when any failed.
//!
//! - rules ([`rules`]): the rulesync source (`~/.config/rulesync-global`, private) staged, the shared
//!   sections spliced in from the global CLAUDE.md, `rulesync generate` run, and its output written as
//!   Codex's AGENTS.md and config.toml, Gemini's GEMINI.md and settings.json, agy's rules, skills,
//!   denies and MCP servers, and opencode's AGENTS.md and MCP block.
//! - codex ([`codex`]): one link per Claude skill in `~/.codex/skills`, `~/.codex/hooks.json` from
//!   `.config/codex/hooks.json`, and Claude's Bash denies as Codex execpolicy rules.
//! - opencode ([`opencode`]): Claude's agents and commands mirrored into opencode's own dirs.
//!
//! `agent-core autopull attach ai-config` runs the same sync after a pull, only when [`fingerprint`]
//! (every input it reads) moved since the last run, and only for a tool whose home is there.
//! Every path is the env var the old scripts read, so a hand run can point one anywhere.

mod codex;
mod opencode;
mod rules;

use std::path::{Path, PathBuf};

use super::autopull::DEPLOY_SECS;
use super::usage;

/// Every path the sync reads or writes.
pub(crate) struct Paths {
    pub(crate) home: PathBuf,
    /// `.config/codex` of the public checkout: hooks.json, config.owned.toml, the splice script.
    codex_dir: PathBuf,
    rulesync_root: PathBuf,
    rulesync_bin: Option<PathBuf>,
    rules_claude_md: PathBuf,
    codex_home: PathBuf,
    claude_home: PathBuf,
    gemini_home: PathBuf,
    opencode_home: PathBuf,
    codex_owned_toml: PathBuf,
    codex_hooks_src: PathBuf,
    codex_bin: String,
    agy_settings: PathBuf,
    agy_mcp: PathBuf,
    claude_src: PathBuf,
    /// Seconds each child (the splice, rulesync, codex) may run before it is killed.
    pub(crate) child_secs: u64,
}

impl Paths {
    /// The paths from `var`, each unset one its default under `$HOME` and `$DOTFILES`.
    pub(crate) fn from(var: &dyn Fn(&str) -> Option<String>) -> Paths {
        let home = PathBuf::from(var("HOME").unwrap_or_default());
        let path = |k: &str, default: PathBuf| var(k).map(PathBuf::from).unwrap_or(default);
        let public = path("DOTFILES", home.join(".dotfiles"));
        let codex_dir = public.join(".config/codex");
        let claude_home = path("CLAUDE_HOME", home.join(".claude"));
        let gemini_home = path("GEMINI_HOME", home.join(".gemini"));
        Paths {
            rulesync_root: path("RULESYNC_ROOT", home.join(".config/rulesync-global")),
            rulesync_bin: var("RULESYNC_BIN").map(PathBuf::from),
            rules_claude_md: path("RULES_CLAUDE_MD", claude_home.join("CLAUDE.md")),
            codex_home: path("CODEX_HOME", home.join(".codex")),
            opencode_home: path("OPENCODE_HOME", home.join(".config/opencode")),
            codex_owned_toml: path("CODEX_OWNED_TOML", codex_dir.join("config.owned.toml")),
            codex_hooks_src: path("CODEX_HOOKS_SRC", codex_dir.join("hooks.json")),
            codex_bin: var("CODEX_BIN").unwrap_or_else(|| "codex".into()),
            agy_settings: path(
                "AGY_SETTINGS",
                gemini_home.join("antigravity-cli/settings.json"),
            ),
            agy_mcp: path("AGY_MCP_PATH", gemini_home.join("config/mcp_config.json")),
            claude_src: path("CLAUDE_SRC", home.join(".claude")),
            child_secs: DEPLOY_SECS,
            codex_dir,
            claude_home,
            gemini_home,
            home,
        }
    }

    pub(crate) fn from_env() -> Paths {
        Paths::from(&fleet_base::env_set)
    }
}

/// What a run said, in order, and whether a part failed.
#[derive(Default)]
pub(crate) struct Said {
    /// Each line, `true` for one the old scripts wrote to stderr.
    pub(crate) lines: Vec<(bool, String)>,
    pub(crate) failed: bool,
    /// The line of the first [`Said::fail`], which a page quotes: a command's output and a note
    /// are stderr lines too, and can come first.
    first_fail: Option<String>,
    /// Whether any part ran: an autopull run on a host with no Codex, Gemini or opencode home runs
    /// none, and says nothing.
    pub(crate) ran: bool,
}

impl Said {
    fn out(&mut self, line: impl Into<String>) {
        self.lines.push((false, line.into()));
    }

    fn err(&mut self, line: impl Into<String>) {
        self.lines.push((true, line.into()));
    }

    /// A stderr line that fails the run.
    fn fail(&mut self, line: impl Into<String>) {
        let line = line.into();
        self.first_fail.get_or_insert_with(|| line.clone());
        self.err(line);
        self.failed = true;
    }

    /// The line that says what failed, for a one-line page.
    pub(crate) fn first_err(&self) -> &str {
        self.first_fail.as_deref().unwrap_or("")
    }
}

/// The whole sync. `auto` (the autopull step) leaves out a part whose tool has no home here and a
/// host with no rulesync, which a hand run reports as the failure it is.
pub(crate) fn sync(p: &Paths, auto: bool) -> Said {
    let mut s = Said::default();
    let homes = [&p.codex_home, &p.gemini_home, &p.opencode_home];
    s.ran = !auto || homes.iter().any(|h| h.is_dir());
    if s.ran {
        rules::sync(p, auto, &mut s);
    }
    if !auto || p.codex_home.is_dir() {
        codex::sync(p, &mut s);
    }
    if !auto || p.opencode_home.is_dir() {
        opencode::sync(p, &mut s);
    }
    s
}

/// The sync when [`fingerprint`] differs from the one in `stamp`, recording the new one either
/// way: a failure is said once, and the next change of an input (or a hand run) tries again.
/// `None` when nothing moved.
pub(crate) fn if_changed(p: &Paths, stamp: &Path) -> Option<Said> {
    let now = fingerprint(p);
    let was = std::fs::read_to_string(stamp).unwrap_or_default();
    if was.split_whitespace().next() == Some(now.as_str()) {
        return None;
    }
    let said = sync(p, true);
    let line = if said.failed {
        format!("{now} failed\n")
    } else {
        format!("{now}\n")
    };
    if let Some(dir) = stamp.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    agent_core::files::report_write(stamp, agent_core::files::replace(stamp, line));
    Some(said)
}

/// A hash over every input the sync reads: the rulesync tree, the global CLAUDE.md, Claude's
/// settings, the Codex sources, the skill names, the agents and commands, which tool homes and
/// tools are here, and this binary (a new build may write them differently).
pub(crate) fn fingerprint(p: &Paths) -> String {
    let mut buf: Vec<u8> = Vec::new();
    let mut put = |label: &str, bytes: &[u8]| {
        buf.extend_from_slice(label.as_bytes());
        buf.push(0);
        buf.extend_from_slice(bytes);
        buf.push(0);
    };
    let files = [
        &p.rules_claude_md,
        &p.claude_home.join("settings.json"),
        &p.codex_owned_toml,
        &p.codex_hooks_src,
        &p.codex_dir.join(rules::SPLICE),
    ];
    for f in files {
        put(&f.to_string_lossy(), &std::fs::read(f).unwrap_or_default());
    }
    for root in [
        p.rulesync_root.clone(),
        p.claude_src.join("agents"),
        p.claude_src.join("commands"),
    ] {
        for f in tree(&root).files {
            put(&f.to_string_lossy(), &std::fs::read(&f).unwrap_or_default());
        }
    }
    put(
        "skills",
        codex::skill_names(&p.claude_home.join("skills"))
            .join("\n")
            .as_bytes(),
    );
    let here = |b: bool| if b { "1" } else { "0" };
    let homes: String = [&p.codex_home, &p.gemini_home, &p.opencode_home]
        .iter()
        .map(|h| here(h.is_dir()))
        .collect();
    put("homes", homes.as_bytes());
    let tools = format!(
        "{:?} {}",
        rules::rulesync(p),
        here(codex::found(&p.codex_bin).is_some())
    );
    put("tools", tools.as_bytes());
    let exe = fleet_base::checkout::own_exe()
        .and_then(std::fs::metadata)
        .map(|m| format!("{} {:?}", m.len(), m.modified().ok()))
        .unwrap_or_default();
    put("exe", exe.as_bytes());
    fleet_base::sha256::hex(&buf)
}

/// What [`tree`] found under a dir, links followed.
#[derive(Default)]
struct Tree {
    /// Every file, sorted by path.
    files: Vec<PathBuf>,
    /// Every link that resolves to nothing, as `find -L -type l` lists them.
    broken: Vec<PathBuf>,
}

/// Every file under `dir`, links to files and dirs followed (a dir reached twice is read once, so a
/// link loop ends); none when `dir` is not there.
fn tree(dir: &Path) -> Tree {
    fn walk(dir: &Path, seen: &mut Vec<PathBuf>, t: &mut Tree) {
        let Ok(real) = dir.canonicalize() else { return };
        if seen.contains(&real) {
            return;
        }
        seen.push(real);
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            let path = e.path();
            match std::fs::metadata(&path) {
                Ok(m) if m.is_dir() => walk(&path, seen, t),
                Ok(_) => t.files.push(path),
                Err(_) if path.symlink_metadata().is_ok() => t.broken.push(path),
                Err(_) => {}
            }
        }
    }
    let mut t = Tree::default();
    walk(dir, &mut Vec::new(), &mut t);
    t.files.sort();
    t.broken.sort();
    t
}

/// Write `body` to `path`, or to the file a link there points at: the AGENTS.md and opencode.json
/// opencode reads are stow links into the private checkout, and the write is meant for that file.
/// Owner-only, as every file the sync writes that can hold an MCP token is.
fn write_through(path: &Path, body: impl AsRef<[u8]>) -> std::io::Result<()> {
    let target = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir)?;
    }
    agent_core::files::replace_private(&target, body.as_ref())
}

pub fn run(args: &[String]) -> i32 {
    match args {
        [v] if v == "run" => {
            let said = sync(&Paths::from_env(), false);
            for (err, l) in &said.lines {
                if *err {
                    eprintln!("{l}");
                } else {
                    println!("{l}");
                }
            }
            i32::from(said.failed)
        }
        _ => usage("ai-sync: run"),
    }
}

#[cfg(test)]
mod tests;
