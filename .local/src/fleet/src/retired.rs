//! `knowledge-retired`: the hosts and commands that are gone, as the TSV `notes knowledge` reads,
//! `kind<TAB>name<TAB>why` a line.
//!
//! Nothing here is a hand-kept list; both halves come from git history, so a host or command is
//! retired the moment its own source of truth drops it:
//! - host: every host that was ever in the home-config Ansible inventory and is not in it now, read
//!   from the mainline's remote-tracking ref (hosts.rs), never the working tree; plus the names the
//!   hardware went by (`.config/notes/retired-aliases.tsv`, `host<TAB>alias`): "M3 Ultra" is the chip
//!   of the sold mac-studio and no inventory ever held it, so a page proposing work on it read as live
//!   (ar-3309);
//! - command: every file deleted from `.local/bin` in either dotfiles repo that is not back in one,
//!   not on PATH and not a skill (a page naming `night-shift` means the skill).
//!
//! `notes knowledge lint --retired` counts the knowledge lines that still name one as live, and
//! `notes knowledge apply --retired` refuses an op that adds one (notes-cli knowledge_retired.rs).
//! Exit 1 when the inventory cannot be read: an empty list would read as "nothing is retired".

use crate::hosts;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use yaml_rust2::{Yaml, YamlLoader};

const TOOL: &str = "knowledge-retired";
const INVENTORY: &str = "ansible/inventory.yml";

fn fail(msg: &str) -> i32 {
    eprintln!("{TOOL}: {msg}");
    1
}

/// `git -C dir args`: stdout when it exits 0.
fn git(dir: &str, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(dir).args(args);
    let out = crate::output(&mut cmd).ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Every host name under a `hosts:` mapping anywhere in the inventory.
fn hosts_of(node: &Yaml, acc: &mut BTreeSet<String>) {
    match node {
        Yaml::Hash(h) => {
            for (k, v) in h {
                match (k.as_str(), v) {
                    (Some("hosts"), Yaml::Hash(names)) => {
                        acc.extend(names.keys().filter_map(|n| n.as_str().map(String::from)));
                    }
                    _ => hosts_of(v, acc),
                }
            }
        }
        Yaml::Array(items) => items.iter().for_each(|i| hosts_of(i, acc)),
        _ => {}
    }
}

fn inventory_hosts(text: &str) -> Option<BTreeSet<String>> {
    let docs = YamlLoader::load_from_str(text).ok()?;
    let mut acc = BTreeSet::new();
    docs.iter().for_each(|d| hosts_of(d, &mut acc));
    Some(acc)
}

/// Every host that was ever in the inventory at `rf` and is not in its newest revision.
fn gone_hosts(hc: &str, rf: &str) -> Result<BTreeSet<String>, String> {
    let revs = git(hc, &["log", "--format=%H", rf, "--", INVENTORY]).unwrap_or_default();
    let revs: Vec<&str> = revs.split_whitespace().collect();
    let Some(newest) = revs.first() else {
        return Err(format!("{rf} in {hc} has no history for {INVENTORY}"));
    };
    let show = |r: &str| git(hc, &["show", &format!("{r}:{INVENTORY}")]);
    let now = show(newest)
        .and_then(|t| inventory_hosts(&t))
        .ok_or_else(|| format!("cannot read {rf}:{INVENTORY}"))?;
    if now.is_empty() {
        return Err(format!("{rf}:{INVENTORY} lists no hosts"));
    }
    let mut ever = BTreeSet::new();
    for r in &revs[1..] {
        // A revision that deleted or broke the file names no hosts.
        if let Some(h) = show(r).and_then(|t| inventory_hosts(&t)) {
            ever.extend(h);
        }
    }
    Ok(ever.difference(&now).cloned().collect())
}

/// The alias file's `host<TAB>alias` rows, in file order; Err names the malformed lines.
fn read_aliases(text: &str) -> Result<Vec<(String, String)>, String> {
    let (mut rows, mut bad) = (Vec::new(), Vec::new());
    for (i, line) in text.lines().enumerate() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() != 2 || f[0].is_empty() || f[1].is_empty() || line.contains('\r') {
            bad.push(format!("{}: {line}", i + 1));
        } else {
            rows.push((f[0].to_string(), f[1].to_string()));
        }
    }
    if bad.is_empty() {
        Ok(rows)
    } else {
        Err(bad.join("\n"))
    }
}

/// The host lines: each retired host, then the names its hardware went by.
fn host_lines(gone: &BTreeSet<String>, aliases: &[(String, String)]) -> Vec<String> {
    let mut out = Vec::new();
    for h in gone {
        out.push(format!("host\t{h}\tleft the home-config inventory"));
        for (_, alias) in aliases.iter().filter(|(host, _)| host == h) {
            out.push(format!("host\t{alias}\tis the hardware of {h}, which left the home-config inventory"));
        }
    }
    out
}

/// The hyphenated or underscored names under `.local/bin/` in `git log --name-only` text. A bare word
/// is too often also a product, team or persona name (binks is all three), so only such a name counts
/// as a command. Provisional, confidence medium: on 2026-11-19, 24 of the 25 deleted commands were
/// hyphenated and every one of the 18 pages naming the 25th (binks) meant the product. Revisit when
/// a bare deleted command is still run from a page.
fn deleted_names(log: &str) -> Vec<String> {
    log.lines()
        .filter_map(|l| l.strip_prefix(".local/bin/"))
        .filter(|n| !n.contains('/') && n.contains(['-', '_']))
        .map(String::from)
        .collect()
}

fn on_path(name: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    crate::var("PATH").split(':').any(|d| {
        let dir = if d.is_empty() { "." } else { d };
        Path::new(dir)
            .join(name)
            .metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    })
}

fn command_lines(repos: &[String], home: &str, skills: &Path) -> Vec<String> {
    let mut first: Vec<(String, String)> = Vec::new();
    for r in repos {
        let git_dir = Path::new(r).join(".git");
        if !git_dir.is_dir() && !git_dir.is_file() {
            continue;
        }
        let log = git(
            r,
            &["log", "--diff-filter=D", "--name-only", "--format=", "--", ".local/bin/*"],
        )
        .unwrap_or_default();
        let shown = match r.strip_prefix(home) {
            Some(rest) if !home.is_empty() => format!("~{rest}"),
            _ => r.clone(),
        };
        for n in deleted_names(&log) {
            // The first repo that deleted it names it.
            if !first.iter().any(|(k, _)| *k == n) {
                first.push((n, shown.clone()));
            }
        }
    }
    first.sort();
    first
        .into_iter()
        .filter(|(name, _)| {
            let back = repos.iter().any(|r| Path::new(r).join(".local/bin").join(name).exists())
                || skills.join(name).exists();
            !back && !on_path(name)
        })
        .map(|(name, repo)| format!("command\t{name}\twas deleted from {repo}/.local/bin"))
        .collect()
}

pub fn main(_args: &[String]) -> i32 {
    let home = crate::var("HOME");
    let Some(hc) = hosts::inventory_repo() else {
        return fail("no home-config checkout in the project map");
    };
    let Some(rf) = hosts::roster_ref(&hc) else {
        return fail(&format!("{hc} has no main or master tracking a remote"));
    };
    // A ref last fetched long ago lags the forge; refresh it the way a roster read does.
    if let Ok(t) = hosts::Cfg::from_env().timing {
        hosts::fresh(&hc, &rf, &t);
    }
    let aliases_path: PathBuf = match crate::env_set("KNOWLEDGE_RETIRED_ALIASES") {
        Some(p) => p.into(),
        None => match crate::front::local() {
            Ok(l) => l.join("../.config/notes/retired-aliases.tsv"),
            Err(e) => return fail(&e),
        },
    };
    let Ok(text) = std::fs::read_to_string(&aliases_path) else {
        return fail(&format!("cannot read the alias file {}", aliases_path.display()));
    };
    let aliases = match read_aliases(&text) {
        Ok(a) => a,
        Err(bad) => {
            return fail(&format!(
                "{} wants `host<TAB>alias` per line, not:\n{bad}",
                aliases_path.display()
            ))
        }
    };
    let gone = match gone_hosts(&hc, &rf) {
        Ok(g) => g,
        Err(e) => return fail(&e),
    };
    let repos: Vec<String> = match crate::env_set("KNOWLEDGE_RETIRED_REPOS") {
        Some(r) => r.split_whitespace().map(String::from).collect(),
        None => vec![
            crate::env_set("DOTFILES").unwrap_or_else(|| format!("{home}/.dotfiles")),
            crate::env_set("DOTFILES_PRIVATE").unwrap_or_else(|| format!("{home}/.dotfiles-private")),
        ],
    };
    let skills = PathBuf::from(format!("{home}/.claude/skills"));
    for l in host_lines(&gone, &aliases)
        .into_iter()
        .chain(command_lines(&repos, &home, &skills))
    {
        println!("{l}");
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_are_the_keys_of_every_hosts_mapping() {
        let h = inventory_hosts("all:\n  children:\n    a:\n      hosts:\n        x: {}\n        y: {}\n    b:\n      hosts:\n        z:\n").unwrap();
        assert_eq!(h.into_iter().collect::<Vec<_>>(), ["x", "y", "z"]);
    }

    #[test]
    fn an_alias_follows_its_retired_host_only() {
        let rows = read_aliases("# c\nmac-studio\tM3 Ultra\nmac-mini\tM4 Pro\n\n").unwrap();
        let gone: BTreeSet<String> = ["mac-studio".to_string()].into();
        assert_eq!(
            host_lines(&gone, &rows),
            [
                "host\tmac-studio\tleft the home-config inventory",
                "host\tM3 Ultra\tis the hardware of mac-studio, which left the home-config inventory"
            ]
        );
    }

    #[test]
    fn a_malformed_alias_row_is_named_with_its_line_number() {
        assert_eq!(read_aliases("a\tb\nmac-studio M3\n").unwrap_err(), "2: mac-studio M3");
        assert!(read_aliases("a\t\n").is_err());
    }

    #[test]
    fn only_hyphenated_or_underscored_names_directly_under_bin_are_commands() {
        let log = ".local/bin/wave-start\n.local/bin/binks\n.local/bin/a_b\n.local/bin/sub/x-y\n.local/lib/c-d\n";
        assert_eq!(deleted_names(log), ["wave-start", "a_b"]);
    }
}
