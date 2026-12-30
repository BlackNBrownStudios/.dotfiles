//! `repo-layout-check`: does a repo's tracked tree meet `~/.local/src/docs/layout.md`? It reads the
//! files git tracks (at `--ref` when given, else the index and working tree) and the `## Layout`
//! table of `docs/architecture.md`, prints one line per gap and exits 1; no output and 0 for none.
//! Exit 2 is a usage error or a path that is not the root of a git repo. The rules it checks are
//! numbered in layout.md; `usage.txt` lists the gaps.

use crate::ere::{self, Ere};
use std::collections::BTreeSet;
use std::process::Command;

const USAGE: &str = include_str!("layout_check_usage.txt");
const TOOL: &str = "repo-layout-check";

/// A config-shaped file name (rule 4), any case.
const CONFIG_RE: &str = r"\.(json|ya?ml|toml|txt|conf)$";

fn usage(code: i32) -> i32 {
    if code == 0 {
        print!("{USAGE}");
    } else {
        eprint!("{USAGE}");
    }
    code
}

/// `git -C repo args`: stdout when it exits 0.
fn git(repo: &str, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(repo).args(args);
    let out = crate::output(&mut cmd).ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The paths in the first column of the table under `## Layout`, trailing slash dropped.
fn layout_rows(arch: &str) -> Vec<String> {
    let mut rows = Vec::new();
    let mut on = false;
    for line in arch.lines() {
        let line = line.trim_end_matches([' ', '\t', '\r']);
        if line.starts_with("## ") {
            on = line == "## Layout";
            continue;
        }
        let Some(rest) = line.strip_prefix('|') else {
            continue;
        };
        if !on || !rest.trim_start_matches(' ').starts_with('`') {
            continue;
        }
        let cell = rest.split('|').next().unwrap_or("");
        let mut parts = cell.split('`');
        parts.next();
        while let (Some(path), Some(_)) = (parts.next(), parts.next()) {
            rows.push(path.strip_suffix('/').unwrap_or(path).to_string());
        }
    }
    rows
}

/// A row equals the path, or is a glob that matches it with as many slashes: a shell `*` crosses `/`,
/// so the slash counts keep `*.md` the root's and never `docs/a.md`.
fn row_is(row: &str, path: &str) -> bool {
    let slashes = |s: &str| s.matches('/').count();
    slashes(row) == slashes(path) && ere::glob(row, path)
}

fn has_row(rows: &[String], path: &str) -> bool {
    rows.iter().any(|r| row_is(r, path))
}

/// Every gap of the tree `files` against the table `rows`, in the order the rules run.
fn gaps(files: &[&str], rows: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let cfg = Ere::icase(CONFIG_RE);
    if rows.is_empty() {
        out.push("no layout table: docs/architecture.md has no '## Layout' table with backticked paths in its first column".to_string());
    }

    // Rule 1: every top-level entry has a row.
    let tops: BTreeSet<&str> = files
        .iter()
        .map(|f| f.split('/').next().unwrap_or(""))
        .filter(|t| !t.is_empty())
        .collect();
    for top in tops {
        if !rows.is_empty() && !has_row(rows, top) {
            out.push(format!(
                "top-level entry '{top}' has no row in the layout table"
            ));
        }
    }

    // Rule 8: every row names something tracked, a file or a folder above one.
    let mut paths: BTreeSet<&str> = BTreeSet::new();
    for f in files {
        let mut p = *f;
        paths.insert(p);
        while let Some(i) = p.rfind('/') {
            p = &p[..i];
            paths.insert(p);
        }
    }
    for row in rows {
        if paths.contains(row.as_str()) {
            continue;
        }
        let globbed = row.contains(['*', '?', '[']);
        if !(globbed && paths.iter().any(|p| row_is(row, p))) {
            out.push(format!(
                "row '{row}' in the layout table matches nothing git tracks"
            ));
        }
    }

    // Rules 2 and 4: tooling folders hold subsystems, and no config sits loose or in docs/.
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for f in files.iter().filter(|f| !f.is_empty()) {
        if f.starts_with("scripts/") || f.starts_with("tools/") {
            let parts: Vec<&str> = f.split('/').collect();
            if parts.len() > 2 {
                let sub = format!("{}/{}", parts[0], parts[1]);
                if !rows.is_empty() && !has_row(rows, &sub) && seen.insert(sub.clone()) {
                    out.push(format!(
                        "subsystem '{sub}/' has no row in the layout table"
                    ));
                }
                continue;
            }
            let name = parts[1];
            if name.starts_with("README") || name.starts_with('.') {
                continue;
            }
            if cfg.is_match(f) {
                out.push(format!("config file '{f}' at the top of {}/: move it to config/<topic>/ or into its subsystem folder", parts[0]));
            } else {
                out.push(format!(
                    "loose file '{f}' at the top of {}/: move it into a subsystem folder",
                    parts[0]
                ));
            }
        } else if f.starts_with("docs/") && cfg.is_match(f) {
            out.push(format!(
                "config file '{f}' under the docs folder: move it to config/<topic>/"
            ));
        }
    }
    out
}

pub fn main(args: &[String]) -> i32 {
    let (mut rev, mut repo) = (None::<String>, None::<String>);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--ref" => match it.next().filter(|r| !r.is_empty()) {
                Some(r) => rev = Some(r.clone()),
                None => return usage(2),
            },
            "-h" | "--help" => return usage(0),
            f if f.starts_with('-') => {
                eprintln!("{TOOL}: unknown flag {f}");
                return usage(2);
            }
            _ if repo.is_some() => return usage(2),
            _ => repo = Some(a.clone()),
        }
    }
    let Some(repo) = repo else { return usage(2) };
    match check_repo(&repo, rev.as_deref()) {
        Ok(found) => {
            for g in &found {
                println!("{g}");
            }
            i32::from(!found.is_empty())
        }
        Err(code) => code,
    }
}

/// Every gap of `repo`'s tracked tree (at `rev` when given); Err is the exit code of a repo that
/// cannot be read, its reason already said.
fn check_repo(repo: &str, rev: Option<&str>) -> Result<Vec<String>, i32> {
    let at_root = git(repo, &["rev-parse", "--show-prefix"]).is_none_or(|p| p.trim_end().is_empty())
        && git(repo, &["rev-parse", "--git-dir"]).is_some();
    if !at_root {
        eprintln!("{TOOL}: {repo} is not the root of a git repo");
        return Err(2);
    }
    let (files, arch) = match rev {
        Some(r) => (
            git(
                repo,
                &["-c", "core.quotepath=off", "ls-tree", "-r", "--name-only", "--full-tree", r],
            ),
            git(repo, &["show", &format!("{r}:docs/architecture.md")]),
        ),
        None => (
            git(repo, &["-c", "core.quotepath=off", "ls-files"]),
            std::fs::read_to_string(std::path::Path::new(repo).join("docs/architecture.md")).ok(),
        ),
    };
    let files = files.ok_or(2)?;
    let rows = layout_rows(&arch.unwrap_or_default());
    Ok(gaps(&files.lines().collect::<Vec<_>>(), &rows))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(table: &str) -> Vec<String> {
        layout_rows(&format!("# A\n\n## Layout\n\n| Path | What |\n|---|---|\n{table}\n## Next\n| `ignored/` | x |\n"))
    }

    #[test]
    fn rows_read_every_backticked_path_of_the_first_cell_and_drop_the_slash() {
        assert_eq!(
            rows("| `src/`, `*.md` | code |\n| plain | not a row |\n| `a` | b |\n"),
            ["src", "*.md", "a"]
        );
    }

    #[test]
    fn a_glob_row_matches_at_its_own_depth_only() {
        assert!(row_is("*.md", "README.md"));
        assert!(!row_is("*.md", "docs/a.md"));
        assert!(row_is("src", "src"));
    }

    #[test]
    fn a_sound_tree_has_no_gap() {
        let r = rows("| `src/` | c |\n| `scripts/` | s |\n| `scripts/ci/` | ci |\n| `docs/` | d |\n");
        let files = ["src/a.rs", "scripts/ci/run.sh", "scripts/README.md", "docs/a.md"];
        assert!(gaps(&files, &r).is_empty());
    }

    #[test]
    fn each_rule_names_its_gap() {
        let r = rows("| `scripts/` | s |\n| `gone/` | g |\n");
        let files = [
            "stray/a",
            "scripts/run.sh",
            "scripts/opts.yaml",
            "scripts/new/a.sh",
            "scripts/new/b.sh",
            "docs/conf.toml",
        ];
        assert_eq!(
            gaps(&files, &r),
            [
                "top-level entry 'docs' has no row in the layout table",
                "top-level entry 'stray' has no row in the layout table",
                "row 'gone' in the layout table matches nothing git tracks",
                "loose file 'scripts/run.sh' at the top of scripts/: move it into a subsystem folder",
                "config file 'scripts/opts.yaml' at the top of scripts/: move it to config/<topic>/ or into its subsystem folder",
                "subsystem 'scripts/new/' has no row in the layout table",
                "config file 'docs/conf.toml' under the docs folder: move it to config/<topic>/",
            ]
        );
    }

    #[test]
    fn no_table_is_one_gap_and_no_row_gaps() {
        assert_eq!(
            gaps(&["a/b"], &[]),
            ["no layout table: docs/architecture.md has no '## Layout' table with backticked paths in its first column"]
        );
    }

    /// The negative control of the real-tree test below: a planted repo with one top-level entry no row
    /// names and one row that names nothing.
    #[test]
    fn a_planted_repo_gets_exactly_its_two_gaps() {
        let dir = std::env::temp_dir().join(format!("layout-plant-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("docs")).unwrap();
        std::fs::create_dir_all(dir.join("unlisted")).unwrap();
        std::fs::write(
            dir.join("docs/architecture.md"),
            "## Layout\n| `docs/` | d |\n| `gone/` | g |\n",
        )
        .unwrap();
        std::fs::write(dir.join("unlisted/x"), "").unwrap();
        let d = dir.to_str().unwrap();
        for args in [vec!["init", "-q"], vec!["add", "-A"]] {
            let mut cmd = Command::new("git");
            cmd.arg("-C").arg(d).args(args);
            assert!(crate::output(&mut cmd).unwrap().status.success());
        }
        let found = check_repo(d, None);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            found.unwrap(),
            [
                "top-level entry 'unlisted' has no row in the layout table",
                "row 'gone' in the layout table matches nothing git tracks"
            ]
        );
    }

    /// The tree and the layout table in docs/architecture.md name the same things, both ways (layout.md,
    /// rule 8): this repo's own check, run by CI's rust job.
    #[test]
    fn this_repos_tree_meets_its_layout_table() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let root = root.canonicalize().unwrap();
        let found = check_repo(root.to_str().unwrap(), None).unwrap();
        assert!(
            found.is_empty(),
            "the tree and the layout table differ (add the row, or delete the one whose path is gone; the rules: .local/src/docs/layout.md):\n{}",
            found.join("\n")
        );
    }
}
