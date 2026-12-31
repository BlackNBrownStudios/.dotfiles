//! `agent-core context-guard`: the PostToolUse hook on Edit and Write for a file that loads into
//! every session, whose size is paid on every turn: the global CLAUDE.md, a repo root CLAUDE.md or
//! AGENTS.md, or an auto-memory index (`memory/MEMORY.md`). The budgets are in
//! `.config/context-budget/budget.conf` ([`crate::stage_check::context_budget`]); a
//! `CONTEXT_BUDGET_*` variable overrides one for a run, and `CONTEXT_BUDGET_GLOBAL_FILE` names the
//! global file (default ~/.claude/CLAUDE.md). Lessons files have no size branch (`lessons fat` and
//! dream cover them).
//!
//! Every file kind the dups corpus holds (skill-drift's dup_corpus: those above, memory, lessons,
//! SKILL.md, a docs/ or .claude/rules doc, an anchor, an agentctl doc, role or prompt) also gets a
//! restated-instruction check when the edit wrote a line of 90+ chars: a line sharing wording with
//! another home (`skill-drift --dups --file`) is named with both homes and the winner. A docs pair
//! tripped chain-dup_pairs with no warning when only skills and memory were checked (ar-6519).
//! `SKILL_DRIFT_BIN` names the scorer (default: skill-drift on PATH, else this checkout's).
//!
//! It warns and never blocks: exit 2 feeds stderr back to the writer.

// gate: hook-context-budget-guard

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use fleet_base::json::{self, Value};

/// A payload naming none of these is no file the guard reads: every Edit and Write runs it.
const CHEAP: &[&str] = &[
    "MEMORY.md",
    "CLAUDE.md",
    "AGENTS.md",
    "/.agent/lessons/",
    "/memory/",
    "SKILL.md",
    "/docs/",
    "/.claude/rules/",
    "/.agent/anchors/",
    "/agentctl/",
];

/// The dups corpus files that have no size budget, as `[[ $path == <glob> ]]` reads them.
const CORPUS: &[&str] = &[
    "*/memory/*.md",
    "*/SKILL.md",
    "*/.agent/lessons/*.md",
    "*dotfiles*/docs/*.md",
    "*/.local/src/docs/*.md",
    "*dotfiles*/.claude/rules/*.md",
    "*/.agent/anchors/*.md",
    "*/agentctl/*.md",
    "*/agentctl/roles/*.role",
];

/// How many restated lines one warning names.
const MAX_DUPS: usize = 8; // limit(size): the warning stays one screen
/// Only a line this long can pair, so a short edit skips the corpus scan.
const PAIR_MIN_CHARS: usize = 90; // mechanism: a shorter line is a heading or list stub, not a rule

pub fn run(args: &[String]) -> i32 {
    if !args.is_empty() {
        return super::usage("context-guard: takes no arguments (the hook payload is on stdin)");
    }
    let payload = std::io::read_to_string(std::io::stdin()).unwrap_or_default();
    match warning(&payload) {
        Some(w) => {
            eprint!("{w}");
            2
        }
        None => 0,
    }
}

/// `[[ s == pat ]]` for a pattern whose only special character is `*`, which matches any run.
fn glob(pat: &str, s: &str) -> bool {
    let parts: Vec<&str> = pat.split('*').collect();
    let (first, last) = (parts[0], parts[parts.len() - 1]);
    if parts.len() == 1 {
        return s == pat;
    }
    if !s.starts_with(first) || s.len() < first.len() + last.len() || !s.ends_with(last) {
        return false;
    }
    let mut rest = &s[first.len()..s.len() - last.len()];
    for mid in &parts[1..parts.len() - 1] {
        match rest.find(mid) {
            Some(i) => rest = &rest[i + mid.len()..],
            None => return false,
        }
    }
    true
}

fn realpath(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// The budget of `kind`: `CONTEXT_BUDGET_<KIND>` when set, else the conf's.
fn budget(kind: &str, conf: &[String]) -> Option<u64> {
    std::env::var(format!("CONTEXT_BUDGET_{}", kind.to_uppercase()))
        .ok()
        .filter(|v| !v.is_empty())
        .or_else(|| conf.first().cloned())?
        .trim()
        .parse()
        .ok()
}

/// Whether `dir` is the top of its git work tree.
fn repo_root(dir: &Path) -> bool {
    let mut git = Command::new("git");
    git.arg("-C")
        .arg(dir)
        .args(["rev-parse", "--show-toplevel"]);
    git.stdin(Stdio::null()).stderr(Stdio::null());
    fleet_base::output(&mut git)
        .ok()
        .filter(|o| o.status.success())
        .is_some_and(|o| String::from_utf8_lossy(&o.stdout).trim_end() == dir.to_string_lossy())
}

/// The size class of the file: its label and budget kind, or None for a corpus-only file.
fn class(path: &str, real: &Path) -> Option<(String, &'static str)> {
    let global = std::env::var("CONTEXT_BUDGET_GLOBAL_FILE")
        .ok()
        .filter(|g| !g.is_empty())
        .map_or_else(
            || agent_core::session::home().join(".claude/CLAUDE.md"),
            PathBuf::from,
        );
    let real_s = real.to_string_lossy();
    if std::fs::canonicalize(&global).is_ok_and(|g| g == real)
        || glob("*/*dotfiles-private*/.claude/CLAUDE.md", &real_s)
    {
        return Some(("global CLAUDE.md".into(), "global"));
    }
    let base = path.rsplit('/').next().unwrap_or(path);
    if (base == "CLAUDE.md" || base == "AGENTS.md") && real.parent().is_some_and(repo_root) {
        return Some((format!("repo root {base}"), "repo"));
    }
    glob("*/memory/MEMORY.md", path).then(|| ("memory index MEMORY.md".into(), "memory"))
}

/// What the edit wrote: a Write's content, an Edit's new_string, or a MultiEdit's joined.
fn written(input: &Value) -> String {
    for k in ["content", "new_string"] {
        if let Some(s) = input.get(k).and_then(Value::as_str) {
            return s.to_string();
        }
    }
    input
        .at("edits")
        .items()
        .iter()
        .filter_map(|e| e.get("new_string").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The scorer: `SKILL_DRIFT_BIN`, else skill-drift on PATH, else this checkout's.
fn drift_bin() -> PathBuf {
    if let Ok(b) = std::env::var("SKILL_DRIFT_BIN") {
        return PathBuf::from(b);
    }
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .map(|d| d.join("skill-drift"))
        .find(|f| agent_core::paths::executable(f))
        .or_else(|| {
            fleet_base::checkout::local()
                .ok()
                .map(|l| l.join("bin/skill-drift"))
        })
        .unwrap_or_default()
}

/// The pairs of `real` whose line on this side is text the edit wrote, from skill-drift's JSON.
fn dups(scorer_json: &str, real: &str, home: &str, written: &str) -> Vec<String> {
    let Some(v) = json::parse(scorer_json) else {
        return Vec::new();
    };
    v.at("items")
        .items()
        .iter()
        .filter_map(|it| {
            let (a, b) = (it.at("a"), it.at("b"));
            let a_file = a.at("file").text();
            let a_file = a_file
                .strip_prefix('~')
                .map_or_else(|| a_file.clone(), |r| format!("{home}{r}"));
            let (mine, other) = if a_file == real { (a, b) } else { (b, a) };
            written.contains(&mine.at("text").text()).then(|| {
                format!(
                    "    {} line {} restates {} {}:{}; winner: {}",
                    mine.at("home").text(),
                    mine.at("line").text(),
                    other.at("home").text(),
                    other.at("file").text(),
                    other.at("line").text(),
                    it.at("winner").text()
                )
            })
        })
        .collect()
}

/// The warning for a hook payload, None when there is nothing to say.
fn warning(payload: &str) -> Option<String> {
    if !CHEAP.iter().any(|c| payload.contains(c)) {
        return None;
    }
    let v = json::parse(payload)?;
    let input = v.at("tool_input");
    let path = input.get("file_path").and_then(Value::as_str)?.to_string();
    if path.is_empty() || !Path::new(&path).is_file() {
        return None;
    }
    let real = realpath(Path::new(&path));
    let class = class(&path, &real);
    if class.is_none() && !CORPUS.iter().any(|g| glob(g, &path)) {
        return None;
    }
    let mut out = String::new();
    if let Some((kind, key)) = &class {
        let Some(conf) = crate::stage_check::context_budget(key) else {
            return Some(
                "context-guard: .config/context-budget/budget.conf is missing, so no budget is known\n"
                    .into(),
            );
        };
        let bytes = std::fs::metadata(&path).map_or(0, |m| m.len());
        if let Some(max) = budget(key, &conf).filter(|m| bytes > *m) {
            out += &format!(
                "context-guard: {path} ({kind}) is over budget.\n  size {bytes} bytes > {max}\n\n"
            );
            out += "Make room by deleting, not by squeezing: remove what the new text supersedes, merge\n";
            out += "overlapping lines, move detail or history to the doc or memory file it belongs in.\n";
        }
    }
    let wrote = written(input);
    let drift = drift_bin();
    let mut pairs = Vec::new();
    if agent_core::paths::executable(&drift)
        && wrote.lines().any(|l| l.chars().count() >= PAIR_MIN_CHARS)
    {
        let real_s = real.to_string_lossy().into_owned();
        let mut cmd = Command::new(&drift);
        cmd.args(["--dups", "--file", &real_s, "--json"]);
        cmd.stdin(Stdio::null()).stderr(Stdio::null());
        let got = fleet_base::output(&mut cmd);
        if let Ok(o) = got {
            let home = agent_core::session::home().to_string_lossy().into_owned();
            pairs = dups(&String::from_utf8_lossy(&o.stdout), &real_s, &home, &wrote);
        }
    }
    if !pairs.is_empty() {
        out +=
            &format!("context-guard: {path} restates an instruction another home already holds.\n");
        for p in pairs.iter().take(MAX_DUPS) {
            out += &format!("{p}\n");
        }
        out += "\nThe winner keeps the instruction: delete the losing home's line, or leave a one-line\n";
        out += "pointer to the winner (ranks: instruction-homes.json; on a pick, choose one and delete the other).\n";
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_glob_reads_as_bash_reads_it() {
        assert!(glob("*/memory/*.md", "/h/p/memory/a/b.md"));
        assert!(!glob("*/memory/*.md", "/h/p/memories/b.md"));
        assert!(glob("*dotfiles*/docs/*.md", "/h/.dotfiles/docs/ops/a.md"));
        assert!(!glob("*dotfiles*/docs/*.md", "/h/code/app/docs/a.md"));
        assert!(glob("*/SKILL.md", "/s/x/SKILL.md"));
        assert!(glob(
            "*/*dotfiles-private*/.claude/CLAUDE.md",
            "/h/.dotfiles-private/.claude/CLAUDE.md"
        ));
        assert!(!glob("*/memory/MEMORY.md", "/memory/MEMORY.md.bak"));
    }

    #[test]
    fn only_a_pair_whose_line_the_edit_wrote_is_named_from_this_files_side() {
        let j = r#"{"items":[{"a":{"file":"~/l.md","home":"lessons","line":2,"text":"RULE"},"b":{"file":"/g.md","home":"global","line":3,"text":"RULE"},"winner":"global"},
            {"a":{"file":"/g.md","home":"global","line":9,"text":"OTHER"},"b":{"file":"/h/l.md","home":"lessons","line":5,"text":"OTHER"},"winner":"global"}]}"#;
        assert_eq!(
            dups(j, "/h/l.md", "/h", "x RULE y"),
            vec!["    lessons line 2 restates global /g.md:3; winner: global"]
        );
        assert_eq!(dups(j, "/h/l.md", "/h", "OTHER").len(), 1);
        assert!(dups("not json", "/h/l.md", "/h", "RULE").is_empty());
    }

    #[test]
    fn what_an_edit_wrote_is_its_content_new_string_or_edits() {
        let w = |s: &str| written(&json::parse(s).unwrap());
        assert_eq!(w(r#"{"content":""}"#), "");
        assert_eq!(w(r#"{"old_string":"a","new_string":"b"}"#), "b");
        assert_eq!(
            w(r#"{"edits":[{"new_string":"a"},{"new_string":"b"}]}"#),
            "a\nb"
        );
        assert_eq!(w(r#"{}"#), "");
    }
}
