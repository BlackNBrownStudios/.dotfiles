//! What every verb reads: the registry lines, the running sessions, a session's transcript and
//! the few facts read off one (its AI title, last branch, working directory).

use super::Env;
use crate::json::{self, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// One running Claude, as its CLI's `<pid>.json` says. Empty means the file did not say.
pub(crate) struct Live {
    pub id: String,
    pub status: String,
    /// The name it set for itself; empty for a derived one.
    pub name: String,
    pub cwd: String,
    pub start: String,
    pub pid: String,
    pub entry: String,
}

/// Every running session. A failed read is said on stderr, so an empty list never passes for
/// "nothing running"; a file that vanished between the listing and the read is skipped.
pub(crate) fn live() -> &'static [Live] {
    static L: OnceLock<Vec<Live>> = OnceLock::new();
    L.get_or_init(|| match agent_core::live::rows() {
        Ok(rows) => rows.iter().filter_map(live_of).collect(),
        Err(e) => {
            eprintln!(
                "sessions: the live session read failed ({e}), so running sessions are not shown"
            );
            Vec::new()
        }
    })
}

fn live_of(row: &agent_core::live::Row) -> Option<Live> {
    let v = json::parse(&std::fs::read_to_string(&row.file).ok()?)?;
    let id = v.at("sessionId");
    if matches!(id, Value::Null) {
        return None;
    }
    let text = |k: &str| match v.at(k) {
        Value::Null | Value::Bool(false) => String::new(),
        x => x.text(),
    };
    let name = if v.str_at("nameSource") == "derived" {
        String::new()
    } else {
        text("name")
    };
    let start = v
        .at("startedAt")
        .as_f64()
        .map_or(0, |ms| (ms / 1000.0).floor() as i64);
    let pid = match text("pid") {
        p if p.is_empty() => row.pid.clone(),
        p => p,
    };
    let status = match text("status") {
        s if s.is_empty() => "live".to_string(),
        s => s,
    };
    Some(Live {
        id: id.text(),
        status,
        name,
        cwd: text("cwd"),
        start: start.to_string(),
        pid,
        entry: text("entrypoint"),
    })
}

/// The running session `id`, if it is one.
pub(crate) fn live_of_id(id: &str) -> Option<&'static Live> {
    live().iter().find(|l| l.id == id)
}

/// A short, aligned live mark for session `id`. The statuses are the Claude CLI's: busy is
/// mid-turn, waiting wants input, idle is open and waiting on nothing, shell is at the prompt
/// with a background Bash task still running. Empty for a session not running.
pub(crate) fn marker(id: &str) -> &'static str {
    match live_of_id(id).map(|l| l.status.as_str()) {
        None => "",
        Some("busy") => "* busy",
        Some("shell") => "* bg  ",
        Some("waiting") => "o wait",
        Some("idle") => "o idle",
        Some(_) => "o live",
    }
}

/// The registry lines of `project`, or of every project for `--all`.
pub(crate) fn registry(env: &Env, project: &str) -> Vec<Value> {
    if project == "--all" {
        return all(env).to_vec();
    }
    lines(&env.root.join(project).join("sessions.jsonl"))
}

fn all(env: &Env) -> &'static [Value] {
    static A: OnceLock<Vec<Value>> = OnceLock::new();
    A.get_or_init(|| {
        let mut files: Vec<PathBuf> = std::fs::read_dir(&env.root)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path().join("sessions.jsonl"))
            .filter(|f| f.is_file())
            .collect();
        files.sort();
        files.iter().flat_map(|f| lines(f)).collect()
    })
}

fn lines(file: &Path) -> Vec<Value> {
    std::fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .filter_map(json::parse)
        .collect()
}

/// Field `f` of the first registry line, of any project, for session `id`; empty when none has it.
pub(crate) fn lookup(env: &Env, id: &str, f: &str) -> String {
    all(env)
        .iter()
        .find(|v| v.str_at("session_id") == id)
        .map(|v| match v.at(f) {
            Value::Null => String::new(),
            x => x.text(),
        })
        .unwrap_or_default()
}

/// Every account's transcript dirs, as claude-recall (beside this checkout's tools) reads them.
fn roots(env: &Env) -> &'static [PathBuf] {
    static R: OnceLock<Vec<PathBuf>> = OnceLock::new();
    R.get_or_init(|| {
        let (_, out) = crate::code_and_out(
            std::process::Command::new(env.local.join("bin/claude-recall"))
                .arg("roots")
                .stderr(std::process::Stdio::null()),
        );
        out.lines()
            .map(|l| PathBuf::from(crate::field(l, 0)))
            .filter(|p| !p.as_os_str().is_empty())
            .collect()
    })
}

/// The transcripts two levels down the transcript dirs whose file name passes `hit`, as
/// `find <roots> -maxdepth 2 -name <glob>` lists them.
pub(crate) fn transcripts(env: &Env, hit: &dyn Fn(&str) -> bool) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for root in roots(env) {
        for e in std::fs::read_dir(root).into_iter().flatten().flatten() {
            let p = e.path();
            if hit(&e.file_name().to_string_lossy()) {
                out.push(p.clone());
            }
            if p.is_dir() {
                for f in std::fs::read_dir(&p).into_iter().flatten().flatten() {
                    if hit(&f.file_name().to_string_lossy()) {
                        out.push(f.path());
                    }
                }
            }
        }
    }
    out
}

/// Session `id`'s transcript, registered or not.
pub(crate) fn transcript_path(env: &Env, id: &str) -> Option<PathBuf> {
    let t = lookup(env, id, "transcript");
    if !t.is_empty() && Path::new(&t).is_file() {
        return Some(PathBuf::from(t));
    }
    let want = format!("{id}.jsonl");
    transcripts(env, &|n| n == want).into_iter().next()
}

/// The full session id a full id or unique prefix names (case-insensitive): a registered one,
/// else a running one (registration happens on Stop), else a transcript on disk (a headless run
/// that did no work never registers, and one killed before its first Stop is the one most needed).
/// Err after saying on stderr that none or several match.
pub(crate) fn resolve_id(env: &Env, want: &str) -> Result<String, ()> {
    resolve(env, want, true)
}

/// `resolve_id` that says nothing.
pub(crate) fn resolve_id_quiet(env: &Env, want: &str) -> Result<String, ()> {
    resolve(env, want, false)
}

fn resolve(env: &Env, want: &str, say: bool) -> Result<String, ()> {
    let low = want.to_lowercase();
    let pick = |ids: &mut dyn Iterator<Item = String>| -> BTreeSet<String> {
        ids.filter(|i| i.to_lowercase().starts_with(&low)).collect()
    };
    let mut m = pick(&mut all(env).iter().map(|v| v.str_at("session_id").to_string()));
    if m.is_empty() {
        m = pick(&mut live().iter().map(|l| l.id.clone()));
    }
    if m.is_empty() {
        m = transcripts(env, &|n| n.starts_with(want) && n.ends_with(".jsonl"))
            .iter()
            .filter_map(|f| {
                Some(
                    f.file_name()?
                        .to_string_lossy()
                        .strip_suffix(".jsonl")?
                        .to_string(),
                )
            })
            .collect();
    }
    match m.len() {
        0 => {
            if say {
                eprintln!("sessions: no session matching '{want}'");
            }
            Err(())
        }
        1 => Ok(m.into_iter().next().unwrap_or_default()),
        n => {
            if say {
                eprintln!("sessions: '{want}' is ambiguous - matches {n} sessions:");
                for i in &m {
                    eprintln!("  {i}");
                }
            }
            Err(())
        }
    }
}

/// The text of `t`, newest line first.
fn tail_first(t: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(t).unwrap_or_default();
    text.lines().rev().map(str::to_string).collect()
}

/// The session's own rolling AI title, the newest `ai-title` record in its transcript: every
/// session has one, closed ones too, where the live `<pid>.json` is long gone.
pub(crate) fn ai_title(t: Option<&Path>) -> String {
    let Some(t) = t.filter(|t| t.is_file()) else {
        return String::new();
    };
    tail_first(t)
        .iter()
        .find(|l| l.contains("\"type\":\"ai-title\""))
        .and_then(|l| json::parse(l))
        .map(|v| v.str_at("aiTitle").to_string())
        .unwrap_or_default()
}

/// The LAST branch the transcript records, not the first: a session that started on main and
/// branched reports where it ended up. `nonempty` skips a record of an empty branch.
pub(crate) fn last_branch(t: &Path, nonempty: bool) -> Option<String> {
    if !t.is_file() {
        return None;
    }
    tail_first(t).iter().find_map(|l| {
        quoted_values(l, "gitBranch")
            .into_iter()
            .find(|b| !nonempty || !b.is_empty())
    })
}

/// Each `"<key>":"<value>"` value in `text`, in order, the value read up to the next quote as
/// `grep -o '"key":"[^"]*"'` reads it.
pub(crate) fn quoted_values(text: &str, key: &str) -> Vec<String> {
    let open = format!("\"{key}\":\"");
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find(&open) {
        let after = &rest[i + open.len()..];
        let Some(end) = after.find('"') else { break };
        out.push(after[..end].to_string());
        rest = &after[end + 1..];
    }
    out
}

/// Best-effort working directory of session `id`: the running session's own, else the first
/// `cwd` in its transcript's first 40 records; empty when neither is a directory.
pub(crate) fn session_cwd(env: &Env, id: &str) -> String {
    if let Some(l) = live_of_id(id).filter(|l| !l.cwd.is_empty() && Path::new(&l.cwd).is_dir()) {
        return l.cwd.clone();
    }
    let Some(t) = transcript_path(env, id) else {
        return String::new();
    };
    let text = std::fs::read_to_string(t).unwrap_or_default();
    text.lines()
        .take(40) // mechanism: the records a transcript opens with carry its cwd
        .filter_map(json::parse)
        .find_map(|v| {
            v.get("cwd")
                .filter(|c| !matches!(c, Value::Null))
                .map(Value::text)
        })
        .filter(|c| Path::new(c).is_dir())
        .unwrap_or_default()
}

/// An epoch as a compact age: now, 9m, 3h, 2d, 5w. Not a number reads as 0.
pub(crate) fn age(then: &str) -> String {
    let then: i64 = if !then.is_empty() && then.bytes().all(|b| b.is_ascii_digit()) {
        then.parse().unwrap_or(0)
    } else {
        0
    };
    let d = (crate::clock::now() - then).max(0);
    match d {
        d if d < 60 => "now".into(),
        d if d < 3600 => format!("{}m", d / 60),
        d if d < 86_400 => format!("{}h", d / 3600),
        d if d < 604_800 => format!("{}d", d / 86_400),
        d => format!("{}w", d / 604_800),
    }
}

/// `s` with a leading `$HOME` shown as `~`, as bash's `${s/#$HOME/\~}` shows it.
pub(crate) fn tilde(s: &str) -> String {
    let home = agent_core::session::home().display().to_string();
    match s.strip_prefix(&home) {
        Some(rest) if !home.is_empty() => format!("~{rest}"),
        _ => s.to_string(),
    }
}

/// The first `n` characters of `s`.
pub(crate) fn chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_values_reads_each_value_up_to_its_quote() {
        let l = r#"{"gitBranch":"main","x":1,"gitBranch":"","gitBranch":"feat"}"#;
        assert_eq!(quoted_values(l, "gitBranch"), ["main", "", "feat"]);
        assert!(quoted_values(l, "prUrl").is_empty());
    }

    #[test]
    fn age_buckets_and_a_non_number() {
        let now = crate::clock::now();
        assert_eq!(age(&now.to_string()), "now");
        assert_eq!(age(&(now - 120).to_string()), "2m");
        assert_eq!(age(&(now - 2 * 86_400).to_string()), "2d");
        assert!(age("null").ends_with('w'));
    }
}
