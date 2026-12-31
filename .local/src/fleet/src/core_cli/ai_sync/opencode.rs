//! Claude's agents and commands mirrored into opencode, which reads `~/.claude/CLAUDE.md` and
//! `~/.claude/skills` natively but has no compat path for agents or commands.
//!
//! - agents: frontmatter cut to `{description, mode: subagent}`. Claude's `tools: "Read, Grep"`
//!   string fails opencode's Record<string, boolean> schema, and `name:` overrides the name the file
//!   gives; both go.
//! - commands: frontmatter cut to `{description}`: a `name:` would collapse namespaced commands
//!   (a/b.md -> "b") into collisions. Subdirectories stay, so Claude's /a:b is opencode's /a/b.
//!
//! The source is the deployed `~/.claude` (`CLAUDE_SRC`), where stow merges the public and private
//! agents and commands, so stow must have run first: a source with no agent or command, or a broken
//! link in it, fails before anything is deleted. The files written are listed in a manifest, so a
//! re-run drops a renamed or removed one and never touches opencode's own.

use std::path::{Path, PathBuf};

use yaml_rust2::{Yaml, YamlEmitter, YamlLoader};

use super::{tree, write_through, Paths, Said, Tree};

/// The list of files the last run wrote, under opencode's home.
const MANIFEST: &str = ".claude-assets-manifest"; // mechanism: the name earlier syncs wrote

pub(super) fn sync(p: &Paths, s: &mut Said) {
    let src = &p.claude_src;
    let Some((agents, commands)) = source(src, s) else {
        return;
    };
    let dst = &p.opencode_home;
    let manifest = dst.join(MANIFEST);
    for rel in std::fs::read_to_string(&manifest)
        .unwrap_or_default()
        .lines()
    {
        if !rel.is_empty() {
            let _ = std::fs::remove_file(dst.join(rel));
        }
    }
    let mut written: Vec<String> = Vec::new();
    // Agents: the files directly in agents/, as Claude reads them.
    let mut top: Vec<PathBuf> = agents
        .files
        .iter()
        .filter(|f| md(f) && f.parent() == Some(src.join("agents").as_path()))
        .cloned()
        .collect();
    top.sort();
    for f in top {
        let name = f
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        mirror(&f, &format!("agents/{name}"), true, dst, s, &mut written);
    }
    let root = src.join("commands");
    for f in commands.files.iter().filter(|f| md(f)) {
        let rel = f
            .strip_prefix(&root)
            .unwrap_or(f)
            .to_string_lossy()
            .into_owned();
        mirror(f, &format!("commands/{rel}"), false, dst, s, &mut written);
    }
    let list: String = written.iter().map(|w| format!("{w}\n")).collect();
    let list = if list.is_empty() {
        "\n".to_string()
    } else {
        list
    };
    if let Err(e) = write_through(&manifest, list) {
        s.fail(format!("could not write {}: {e}", manifest.display()));
    }
    let n_agents = written.iter().filter(|w| w.starts_with("agents")).count();
    s.out(format!(
        "synced {} files into {} ({n_agents} agents, {} commands)",
        written.len(),
        dst.display(),
        written.len() - n_agents
    ));
}

/// The agents and commands trees under `src`, or none (said in `s`) when the source is missing,
/// holds no markdown, or has a broken link: each means stow has not run, and the mirror stays.
fn source(src: &Path, s: &mut Said) -> Option<(Tree, Tree)> {
    if !src.is_dir() {
        s.fail(format!(
            "Missing Claude source directory: {}",
            src.display()
        ));
        return None;
    }
    let agents = tree(&src.join("agents"));
    let commands = tree(&src.join("commands"));
    if !agents.files.iter().chain(&commands.files).any(|f| md(f)) {
        s.fail(format!(
            "No agents or commands under {} (has stow run?); opencode's mirror left as it is",
            src.display()
        ));
        return None;
    }
    let broken: Vec<&PathBuf> = agents.broken.iter().chain(&commands.broken).collect();
    if !broken.is_empty() {
        s.fail(format!(
            "Broken links under {}; opencode's mirror left as it is:",
            src.display()
        ));
        broken
            .iter()
            .for_each(|b| s.err(format!("  {}", b.display())));
        return None;
    }
    Some((agents, commands))
}

fn md(f: &Path) -> bool {
    f.extension().is_some_and(|e| e == "md")
}

/// One source file written at `rel` under `dst`, its frontmatter cut down.
fn mirror(f: &Path, rel: &str, agent: bool, dst: &Path, s: &mut Said, written: &mut Vec<String>) {
    let Ok(text) = std::fs::read_to_string(f) else {
        return s.err(format!("skip (unreadable): {}", f.display()));
    };
    let (data, body) = split_frontmatter(&text);
    let stem = f.file_stem().unwrap_or_default().to_string_lossy();
    let description = data
        .and_then(|d| d.get(&Yaml::String("description".into())).map(py_str))
        .unwrap_or_else(|| stem.into_owned());
    let mut fm = yaml_rust2::yaml::Hash::new();
    fm.insert(
        Yaml::String("description".into()),
        Yaml::String(description.trim().to_string()),
    );
    if agent {
        fm.insert(Yaml::String("mode".into()), Yaml::String("subagent".into()));
    }
    let out = format!("---\n{}---\n\n{}", dump(&Yaml::Hash(fm)), body.trim_start());
    match write_through(&dst.join(rel), out) {
        Ok(()) => written.push(rel.to_string()),
        Err(e) => s.fail(format!("could not write {}: {e}", dst.join(rel).display())),
    }
}

/// A mapping as block YAML, one `key: value` a line, ending in a newline.
fn dump(y: &Yaml) -> String {
    let mut out = String::new();
    let _ = YamlEmitter::new(&mut out).dump(y);
    let body = out.strip_prefix("---\n").unwrap_or(&out);
    format!("{body}\n")
}

/// A frontmatter value as Python's `str()` printed it: a scalar's text, `True`/`False`, `None`.
fn py_str(y: &Yaml) -> String {
    match y {
        Yaml::String(s) | Yaml::Real(s) => s.clone(),
        Yaml::Integer(i) => i.to_string(),
        Yaml::Boolean(b) => if *b { "True" } else { "False" }.into(),
        Yaml::Null => "None".into(),
        other => {
            let mut out = String::new();
            let _ = YamlEmitter::new(&mut out).dump(other);
            out.strip_prefix("---").unwrap_or(&out).trim().to_string()
        }
    }
}

/// The frontmatter mapping (none when there is none, or it is no mapping) and the body after its
/// closing line. Frontmatter YAML cannot read leaves no mapping and the whole text as the body.
pub(super) fn split_frontmatter(text: &str) -> (Option<yaml_rust2::yaml::Hash>, &str) {
    let Some(end) = text
        .strip_prefix("---\n")
        .and_then(|_| text[4..].find("\n---"))
        .map(|i| i + 4)
    else {
        return (None, text);
    };
    let raw = &text[4..end];
    // The body starts after the line that closes the frontmatter.
    let after = &text[end + 1..];
    let body = after.split_once('\n').map_or("", |(_, b)| b);
    match YamlLoader::load_from_str(raw) {
        Ok(docs) => match docs.into_iter().next() {
            Some(Yaml::Hash(h)) => (Some(h), body),
            _ => (None, body),
        },
        Err(_) => (None, text),
    }
}
