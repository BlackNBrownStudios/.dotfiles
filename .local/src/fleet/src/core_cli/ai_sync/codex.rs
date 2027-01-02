//! Codex's own half: skill links, hooks.json and execpolicy rules.
//!
//! - skills: one link in `CODEX_HOME/skills` per Claude skill, so both read one corpus. A link this
//!   sync made whose skill is gone is pruned; Codex's own `.system` dir and any real dir stay.
//! - hooks: `CODEX_HOME/hooks.json` from `.config/codex/hooks.json` with `$HOME` filled in, refused
//!   when a command names a script that is not there, so a hook never points at nothing.
//! - rules: `CODEX_HOME/rules/claude-deny.rules`, a `forbidden` execpolicy rule per `Bash(...)` entry
//!   of Claude's permissions.deny, so a Codex run is refused what a Claude session is (fleet runs pass
//!   --dangerously-bypass-approvals-and-sandbox, and forbidden rules still bind there). A regular
//!   file: Codex skips a linked .rules file. Prefix rules match whole words, so
//!   `Bash(git push --force*)` becomes `git push --force` exactly; an entry with a wildcard elsewhere,
//!   a pipe, a redirect or an expansion is named, not written, and the PreToolUse hook
//!   deny-list-guard.py applies those with Claude's glob meaning.

use std::path::{Path, PathBuf};

use agent_core::paths::executable;
use fleet_base::json::{self, Value};

use super::super::autopull::capped;
use super::super::plans::relink;
use super::rules::NOT_PREFIX;
use super::{Paths, Said};
use crate::joined;

pub(super) fn sync(p: &Paths, s: &mut Said) {
    link_skills(p, s);
    render_hooks(p, s);
    if let Err(e) = render_rules(p, s) {
        s.fail(e);
    }
}

/// The skills under `dir`: each folder holding a SKILL.md, by name, sorted.
pub(super) fn skill_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().join("SKILL.md").is_file())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| !n.starts_with('.'))
        .collect();
    names.sort();
    names
}

/// `bin` as `command -v` finds it: a path when it has a slash, else on PATH.
pub(super) fn found(bin: &str) -> Option<PathBuf> {
    if bin.contains('/') {
        Some(PathBuf::from(bin)).filter(|b| executable(b))
    } else {
        fleet_base::which(bin)
    }
}

fn link_skills(p: &Paths, s: &mut Said) {
    let src = p.claude_home.join("skills");
    let dst = p.codex_home.join("skills");
    if !src.is_dir() {
        return s.err(format!(
            "  Codex skills: no {}, left as they are",
            src.display()
        ));
    }
    if let Err(e) = std::fs::create_dir_all(&dst) {
        return s.fail(format!("  Codex skills: {}: {e}", dst.display()));
    }
    let mut pruned = 0;
    for e in std::fs::read_dir(&dst).into_iter().flatten().flatten() {
        let t = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        let Ok(target) = std::fs::read_link(&t) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let ours = if target == src.join(&name) {
            !target.exists()
        } else {
            // A renamed skill, or the retired Codex copies.
            target.starts_with(&src) || target.to_string_lossy().contains("/.config/codex/skills/")
        };
        if ours && std::fs::remove_file(&t).is_ok() {
            pruned += 1;
        }
    }
    let mut linked = 0;
    for name in skill_names(&src) {
        let (from, t) = (src.join(&name), dst.join(&name));
        if t.exists()
            && t.symlink_metadata()
                .is_ok_and(|m| !m.file_type().is_symlink())
        {
            s.err(format!(
                "  Codex skills: {} is a real directory, not linked over",
                t.display()
            ));
            continue;
        }
        if std::fs::read_link(&t).ok().as_deref() != Some(from.as_path()) {
            if let Err(e) = relink(&t, &from.to_string_lossy()) {
                s.fail(format!("  Codex skills: {}: {e}", t.display()));
                continue;
            }
        }
        linked += 1;
    }
    s.out(format!(
        "  Codex skills: {linked} linked from {}, {pruned} pruned",
        src.display()
    ));
}

/// Every string in `v` with `$HOME` replaced; keys stay.
fn fill_home(v: &mut Value, home: &str) {
    match v {
        Value::Str(s) => *s = s.replace("$HOME", home),
        Value::Arr(a) => a.iter_mut().for_each(|x| fill_home(x, home)),
        Value::Obj(kv) => kv.iter_mut().for_each(|(_, x)| fill_home(x, home)),
        _ => {}
    }
}

/// The script paths a hook command names: each run of non-spaces from its first `/` to its last
/// `.sh` or `.py`, as `grep -oE '/[^ ]+\.(sh|py)'` finds them.
pub(super) fn scripts(command: &str) -> Vec<&str> {
    command
        .split(' ')
        .filter_map(|tok| {
            let start = tok.find('/')?;
            let end = [".sh", ".py"]
                .iter()
                .filter_map(|ext| {
                    tok.rfind(ext)
                        .filter(|i| *i > start + 1)
                        .map(|i| i + ext.len())
                })
                .max()?;
            Some(&tok[start..end])
        })
        .collect()
}

/// hooks.json rendered, or a failed line and the old file left.
fn render_hooks(p: &Paths, s: &mut Said) {
    let src = &p.codex_hooks_src;
    let Some(mut v) = std::fs::read_to_string(src)
        .ok()
        .and_then(|t| json::parse(&t))
    else {
        return s.fail(format!(
            "Codex hooks: {} is not JSON; hooks.json left as it is",
            src.display()
        ));
    };
    fill_home(&mut v, &p.home.to_string_lossy());
    let hooks = v.at("hooks");
    let missing: Vec<String> = hooks
        .entries()
        .iter()
        .flat_map(|(_, groups)| groups.items())
        .flat_map(|g| g.at("hooks").items())
        .flat_map(|h| scripts(h.str_at("command")))
        .filter(|path| !Path::new(path).is_file())
        .map(|path| format!("  {path}"))
        .collect();
    if !missing.is_empty() {
        s.fail("Codex hooks: not written, these scripts are not there:");
        return missing.into_iter().for_each(|l| s.err(l));
    }
    let dst = p.codex_home.join("hooks.json");
    let _ = std::fs::create_dir_all(&p.codex_home);
    if let Err(e) =
        agent_core::files::replace_private(&dst, format!("{}\n", v.to_pretty()).as_bytes())
    {
        return s.fail(format!(
            "Codex hooks: could not write {}: {e}",
            dst.display()
        ));
    }
    let mut events: Vec<&str> = hooks.entries().iter().map(|(k, _)| k.as_str()).collect();
    events.sort_unstable();
    s.out(format!(
        "  Codex hooks: {} ({})",
        dst.display(),
        events.join(", ")
    ));
}

/// One Claude deny read as a prefix rule.
enum Deny {
    /// Not a whole-word prefix: named, no rule.
    Skip(String),
    /// A rule; `glued` when a glob stuck to its last word was dropped, so a longer word passes.
    Rule {
        entry: String,
        words: Vec<String>,
        glued: bool,
    },
}

fn deny_of(entry: &str) -> Option<Deny> {
    let e = entry.strip_prefix("Bash(")?.strip_suffix(')')?;
    let t = e.strip_suffix(" *").unwrap_or(e);
    let glued = t
        .strip_suffix('*')
        .and_then(|r| r.chars().last())
        .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    let pat = if glued { &t[..t.len() - 1] } else { t };
    let words: Vec<String> = pat
        .split(' ')
        .filter(|w| !w.is_empty())
        .map(String::from)
        .collect();
    if pat.contains(NOT_PREFIX) || words.is_empty() {
        return Some(Deny::Skip(e.to_string()));
    }
    Some(Deny::Rule {
        entry: e.to_string(),
        words,
        glued,
    })
}

/// The execpolicy text for the `Bash(...)` denies in `deny`: the `# skipped:` lines, the
/// `# narrowed:` lines, then one rule per distinct pattern, sorted.
pub(super) fn deny_rules(deny: &[Value]) -> Vec<String> {
    let all: Vec<Deny> = deny
        .iter()
        .filter_map(Value::as_str)
        .filter_map(deny_of)
        .collect();
    let mut out: Vec<String> = all
        .iter()
        .filter_map(|d| match d {
            Deny::Skip(e) => Some(format!("# skipped: Bash({e}) is not a whole-word prefix")),
            Deny::Rule { .. } => None,
        })
        .collect();
    out.extend(all.iter().filter_map(|d| match d {
        Deny::Rule {
            entry,
            words,
            glued: true,
        } => Some(format!(
            "# narrowed: Bash({entry}) is forbidden only as {}; a longer word passes",
            words.join(" ")
        )),
        _ => None,
    }));
    let mut rules: Vec<(&Vec<String>, &String)> = all
        .iter()
        .filter_map(|d| match d {
            Deny::Rule { entry, words, .. } => Some((words, entry)),
            Deny::Skip(_) => None,
        })
        .collect();
    rules.sort_by(|a, b| a.0.cmp(b.0));
    rules.dedup_by(|a, b| a.0 == b.0);
    out.extend(rules.into_iter().map(|(words, entry)| {
        let pattern = Value::Arr(words.iter().map(|w| Value::Str(w.clone())).collect());
        format!(
            "prefix_rule(pattern={}, decision=\"forbidden\", justification={})",
            pattern.to_json(),
            json::quote(&format!(
                "Claude denies Bash({entry}) in ~/.claude/settings.json"
            ))
        )
    }));
    out
}

fn render_rules(p: &Paths, s: &mut Said) -> Result<(), String> {
    let settings = p.claude_home.join("settings.json");
    let dst = p.codex_home.join("rules/claude-deny.rules");
    if !settings.is_file() {
        s.err(format!(
            "  Codex rules: no {}, left as they are",
            settings.display()
        ));
        return Ok(());
    }
    // One rules file that does not parse drops every rule Codex has, so none is written unchecked.
    let Some(codex) = found(&p.codex_bin) else {
        s.err(format!(
            "  Codex rules: no {} to check them with, not written",
            p.codex_bin
        ));
        return Ok(());
    };
    let v = std::fs::read_to_string(&settings)
        .ok()
        .and_then(|t| json::parse(&t))
        .ok_or_else(|| {
            format!(
                "Codex rules: {} is not JSON; rules left as they are",
                settings.display()
            )
        })?;
    let mut body = format!(
        "# Written by agent-core ai-sync from {} permissions.deny; edit that list, not this file.\n",
        settings.display()
    );
    for l in deny_rules(v.dig(&["permissions", "deny"]).items()) {
        body.push_str(&l);
        body.push('\n');
    }
    install_checked(p, &codex, &dst, &body)?;
    let n = |head: &str| body.lines().filter(|l| l.starts_with(head)).count();
    s.out(format!(
        "  Codex rules: {} ({} forbidden, {} narrowed, {} skipped; the # lines name the Claude denies Codex holds in part or not at all)",
        dst.display(),
        n("prefix_rule"),
        n("# narrowed"),
        n("# skipped")
    ));
    Ok(())
}

/// `body` written to `dst` only once `codex execpolicy check` accepts it, through a temp beside it;
/// an unchanged file is left untouched.
fn install_checked(p: &Paths, codex: &Path, dst: &Path, body: &str) -> Result<(), String> {
    let tmp = agent_core::files::with_suffix(dst, ".tmp");
    let wrote = dst
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&tmp, body));
    if let Err(e) = wrote {
        return Err(format!(
            "Codex rules: could not write {}: {e}",
            tmp.display()
        ));
    }
    let (rc, _) = joined(&mut capped(
        p.child_secs,
        &codex.to_string_lossy(),
        &[
            "execpolicy",
            "check",
            "--rules",
            &tmp.to_string_lossy(),
            "true",
        ],
    ));
    if rc != 0 {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!(
            "Codex rules: {} execpolicy {} (exit {rc}); {} left as it is",
            p.codex_bin,
            if rc == 124 {
                "check timed out"
            } else {
                "rejects the rendered rules"
            },
            dst.display()
        ));
    }
    // The checked temp only proves the body: the body itself replaces dst.
    let _ = std::fs::remove_file(&tmp);
    if std::fs::read_to_string(dst).ok().as_deref() == Some(body) {
        return Ok(());
    }
    if let Err(e) = agent_core::files::replace(dst, body) {
        return Err(format!(
            "Codex rules: could not write {}: {e}",
            dst.display()
        ));
    }
    Ok(())
}
