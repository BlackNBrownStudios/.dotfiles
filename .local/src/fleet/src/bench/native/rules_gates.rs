//! `rules --gates [<base>]`: the gate code held against the register. A gate names its row beside the
//! refusal with `# gate: <id>` (`// gate: <id>` in Rust), so none merges without a row, and a row says who
//! asked. One line per problem, 1 when any:
//!
//! - a marker naming a row that does not exist, or one inside a continued command, which would swallow it;
//! - a hook that denies or blocks and names no row;
//! - against the merge base with `<base>` (default origin/main; no base, no diff check), a refusal a gate
//!   tool gained with no marker within GATE_NEAR lines above it (`# gate: none` marks a usage error);
//! - a GATE_TOOLS entry that is no script file (gone, or a link to a built binary), whose refusals the
//!   scan would drop unseen. A directory entry stands for the Rust sources in it.

use super::{conf, io};
use crate::bench::board;
use agent_core::forge::remote::git;
use fleet_base::ere::Ere;
use fleet_base::json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// The most of an unmarked refusal's line the report quotes.
const QUOTE_MAX: usize = 90; // limit(size): one report line

struct Marks {
    marker: Ere,
    deny: Ere,
    refuse: Ere,
    near: usize,
}

/// Every file under `dir` one of `ends` ends, sorted, as paths under `root`.
fn files_in(root: &Path, dir: &str, ends: &[&str]) -> Vec<String> {
    let mut found = Vec::new();
    let mut dirs = vec![dir.to_string()];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(root.join(&d))
            .into_iter()
            .flatten()
            .flatten()
        {
            let path = format!("{d}/{}", e.file_name().to_string_lossy());
            match e.file_type() {
                Ok(t) if t.is_dir() => dirs.push(path),
                Ok(t) if t.is_file() && ends.iter().any(|x| path.ends_with(x)) => found.push(path),
                _ => {}
            }
        }
    }
    found.sort_by(|a, b| fleet_base::ere::collate(a, b));
    found
}

/// The script files GATE_TOOLS names, and a line for each entry that names none.
fn tools(root: &Path, list: &str) -> (Vec<String>, Vec<String>) {
    let (mut files, mut lines) = (Vec::new(), Vec::new());
    for entry in list.split_whitespace() {
        let mut named = files_in(root, entry, &[".rs"]);
        if named.is_empty() {
            named.push(entry.to_string());
        }
        for f in named {
            match std::fs::symlink_metadata(root.join(&f)) {
                Ok(m) if m.is_file() => files.push(f),
                _ => lines.push(format!("missing gate tool: {f}: GATE_TOOLS names no script file at this path; list the bash or Rust source that holds the refusals")),
            }
        }
    }
    (files, lines)
}

/// The marker problems of one file; `hook` holds it to naming a row when it denies or blocks.
fn markers(f: &str, body: &str, ids: &HashSet<String>, hook: bool, m: &Marks) -> Vec<String> {
    let all: Vec<&str> = body.lines().collect();
    let mut lines = Vec::new();
    let mut marked = false;
    for (i, l) in all.iter().enumerate().filter(|(_, l)| m.marker.is_match(l)) {
        marked = true;
        let (n, id) = (i + 1, m.marker.group(l, 2));
        if i > 0 && all[i - 1].ends_with('\\') {
            lines.push(format!("misplaced gate: {f}:{n}: the marker sits inside a continued command, which it would swallow; put it above the command"));
        }
        if id != "none" && !ids.contains(&id) {
            lines.push(format!(
                "unregistered gate: {f}:{n}: gate: {id} has no row in the register"
            ));
        }
    }
    if hook && !marked && all.iter().any(|l| m.deny.is_match(l)) {
        lines.push(format!(
            "unmarked gate: {f}: it denies or blocks and names no register row (# gate: <id>)"
        ));
    }
    lines
}

/// The refusal lines a `-U0` diff adds: file, line number and text. One the same diff removes is a moved
/// line (a function moved between a tool's files), marked already at the base: it is waived once a removal.
fn added(diff: &str, refuse: &Ere) -> Vec<(String, usize, String)> {
    let comment = Ere::new("^[[:space:]]*(#|//)");
    let start = Ere::new(r"\+([0-9]+)");
    let refusal = |t: &str| !comment.is_match(t) && refuse.is_match(t);
    let (mut file, mut n) = (String::new(), 0);
    let mut gone: HashMap<&str, usize> = HashMap::new();
    let mut new = Vec::new();
    let trim = |t: &'_ str| -> (usize, usize) {
        let s = t.trim_start_matches([' ', '\t']);
        (t.len() - s.len(), t.trim_end_matches([' ', '\t']).len())
    };
    let bare = |t| {
        let (a, b) = trim(t);
        t.get(a..b).unwrap_or("")
    };
    for l in diff.lines() {
        if let Some(f) = l.strip_prefix("+++ b/") {
            file = f.to_string();
        } else if l.starts_with("--- ") {
        } else if l.starts_with("@@") {
            n = start.group(l, 1).parse().unwrap_or(0);
        } else if let Some(t) = l.strip_prefix('-') {
            if refusal(t) {
                *gone.entry(bare(t)).or_default() += 1;
            }
        } else if let Some(t) = l.strip_prefix('+') {
            if refusal(t) {
                new.push((file.clone(), n, t));
            }
            n += 1;
        }
    }
    new.into_iter()
        .filter(|(_, _, t)| match gone.get_mut(bare(t)) {
            Some(left) if *left > 0 => {
                *left -= 1;
                false
            }
            _ => true,
        })
        .map(|(f, n, t)| (f, n, t.to_string()))
        .collect()
}

/// The refusals `files` gained since the merge base with no marker near above.
fn unmarked(root: &Path, base: &str, files: &[String], m: &Marks) -> Vec<String> {
    let root_dir = root.to_string_lossy();
    let Some(mb) = git(&root_dir, &["merge-base", "HEAD", base]) else {
        return Vec::new();
    };
    // a split tool's old single file, .local/bin/<tool>, is where its libs' refusals came from
    let legacy = files.iter().filter_map(|f| {
        let (tool, _) = f.strip_prefix(".local/src/")?.split_once('/')?;
        Some(format!(".local/bin/{tool}"))
    });
    let paths: Vec<String> = files.iter().cloned().chain(legacy).collect();
    let mut args = vec!["diff", "--no-color", "--no-ext-diff", "--src-prefix=a/"];
    args.extend(["--dst-prefix=b/", "-U0", &mb, "--"]);
    args.extend(paths.iter().map(String::as_str));
    let diff = git(&root_dir, &args).unwrap_or_default();
    let mut bodies: BTreeMap<String, String> = BTreeMap::new();
    added(&diff, &m.refuse)
        .into_iter()
        .filter(|(f, n, _)| {
            let body = bodies
                .entry(f.clone())
                .or_insert_with(|| io::text(&root.join(f)));
            let from = n.saturating_sub(m.near).max(1);
            !body
                .lines()
                .skip(from - 1)
                .take(n + 1 - from)
                .any(|l| m.marker.is_match(l))
        })
        .map(|(f, n, t)| {
            let t: String = t.chars().take(QUOTE_MAX).collect();
            format!("unmarked refusal: {f}:{n}: an added refusal names no register row; add # gate: <id> (or # gate: none for a usage error) above it: {t}")
        })
        .collect()
}

fn scan(root: &Path, base: &str) -> Result<Vec<String>, String> {
    let hooks = conf::get("GATE_HOOKS_DIR");
    let m = Marks {
        marker: Ere::new(&conf::get("GATE_MARKER_ERE")),
        deny: Ere::new(&conf::get("GATE_DENY_ERE")),
        refuse: Ere::new(&conf::get("GATE_REFUSE_ERE")),
        near: usize::try_from(conf::whole("GATE_NEAR")?).unwrap_or(0),
    };
    let ids: HashSet<String> = board::values(Path::new(&conf::get("RULES_REGISTER")))
        .unwrap_or_default()
        .iter()
        .filter(|r| *r.at("id") != Value::Null)
        .map(|r| r.at("id").text())
        .collect();
    let (mut files, mut lines) = tools(root, &conf::get("GATE_TOOLS"));
    files.extend(files_in(root, &hooks, &[".py", ".sh"]));
    if files.is_empty() {
        return Err(format!("no gate code under {}", root.display()));
    }
    for f in &files {
        let hook = f.starts_with(&format!("{hooks}/"));
        lines.extend(markers(f, &io::text(&root.join(f)), &ids, hook, &m));
    }
    lines.extend(unmarked(root, base, &files, &m));
    Ok(lines)
}

/// GATE_ROOT, else the repo this binary was built in.
fn root() -> Result<PathBuf, String> {
    match std::env::var_os("GATE_ROOT").filter(|v| !v.is_empty()) {
        Some(r) => Ok(PathBuf::from(r)),
        None => Ok(fleet_base::checkout::local()?
            .parent()
            .map(PathBuf::from)
            .unwrap_or_default()),
    }
}

pub(super) fn verb(base: &str) -> i32 {
    let base = if base.is_empty() { "origin/main" } else { base };
    match root().and_then(|r| scan(&r, base)) {
        Ok(lines) => {
            lines.iter().for_each(|l| io::out(&format!("{l}\n")));
            i32::from(!lines.is_empty())
        }
        Err(e) => {
            io::say(&format!("rules --gates: {e}"));
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moved_refusal_is_waived_once_a_removal() {
        let diff = "--- a/x\n+++ b/x\n@@ -3 +2,0 @@\n-  die \"no\"\n@@ -9,0 +9,4 @@\n+die \"no\"\n+  die \"no\"\n+# die here\n+die \"new\"\n";
        let got = added(diff, &Ere::new(&conf::get("GATE_REFUSE_ERE")));
        let got: Vec<_> = got
            .iter()
            .map(|(f, n, t)| (f.as_str(), *n, t.as_str()))
            .collect();
        assert_eq!(got, [("x", 10, "  die \"no\""), ("x", 12, "die \"new\"")]);
    }

    #[test]
    fn a_marker_names_a_row_and_never_sits_in_a_continued_command() {
        let m = Marks {
            marker: Ere::new(&conf::get("GATE_MARKER_ERE")),
            deny: Ere::new(&conf::get("GATE_DENY_ERE")),
            refuse: Ere::new(&conf::get("GATE_REFUSE_ERE")),
            near: 6,
        };
        let ids = HashSet::from(["known".to_string()]);
        let lines = |body: &str| markers("h.sh", body, &ids, true, &m);
        assert!(lines("# gate: known\nexit 2\n").is_empty());
        assert!(lines("// gate: none\nexit 2\n").is_empty());
        assert!(lines("a \\\n# gate: known\n")[0].starts_with("misplaced gate: h.sh:2: "));
        assert!(lines("# gate: gone\n")[0].starts_with("unregistered gate: h.sh:1: gate: gone "));
        assert!(lines("exit 2\n")[0].starts_with("unmarked gate: h.sh: "));
    }
}
