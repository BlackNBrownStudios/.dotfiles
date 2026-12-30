//! `repo-layout-check`: does a repo's tracked tree meet `~/.local/src/docs/layout.md`? It reads the
//! files git tracks (at `--ref` when given, else the index and working tree) and the `## Layout`
//! table of `docs/architecture.md`, prints one line per gap and exits 1; no output and 0 for none.
//! Exit 2 is a usage error or a path that is not the root of a git repo. The rules it checks are
//! numbered in layout.md; `usage.txt` lists the gaps.

use agent_core::forge::remote::git;
use fleet_base::ere::{self, Ere};
use std::collections::BTreeSet;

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
            if !path.is_empty() {
                rows.push(path.strip_suffix('/').unwrap_or(path).to_string());
            }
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

/// Rule 1: every top-level entry has a row.
fn rule_tops(files: &[&str], rows: &[String]) -> Vec<String> {
    let tops: BTreeSet<&str> = files
        .iter()
        .map(|f| f.split('/').next().unwrap_or(""))
        .filter(|t| !t.is_empty())
        .collect();
    tops.into_iter()
        .filter(|t| !rows.is_empty() && !has_row(rows, t))
        .map(|t| format!("top-level entry '{t}' has no row in the layout table"))
        .collect()
}

/// Rule 8: every row names something tracked, a file or a folder above one.
fn rule_rows(files: &[&str], rows: &[String]) -> Vec<String> {
    let mut paths: BTreeSet<&str> = BTreeSet::new();
    for f in files {
        let mut p = *f;
        paths.insert(p);
        while let Some(i) = p.rfind('/') {
            p = &p[..i];
            paths.insert(p);
        }
    }
    rows.iter()
        .filter(|row| !paths.contains(row.as_str()))
        .filter(|row| !(row.contains(['*', '?', '[']) && paths.iter().any(|p| row_is(row, p))))
        .map(|row| format!("row '{row}' in the layout table matches nothing git tracks"))
        .collect()
}

/// The gap of one file under scripts/ or tools/, None when it is fine.
fn tooling_gap(f: &str, rows: &[String], cfg: &Ere, seen: &mut BTreeSet<String>) -> Option<String> {
    let parts: Vec<&str> = f.split('/').collect();
    if parts.len() > 2 {
        let sub = format!("{}/{}", parts[0], parts[1]);
        let gap = !rows.is_empty() && !has_row(rows, &sub) && seen.insert(sub.clone());
        return gap.then(|| format!("subsystem '{sub}/' has no row in the layout table"));
    }
    let name = parts[1];
    if name.starts_with("README") || name.starts_with('.') {
        return None;
    }
    Some(if cfg.is_match(f) {
        format!("config file '{f}' at the top of {}/: move it to config/<topic>/ or into its subsystem folder", parts[0])
    } else {
        format!(
            "loose file '{f}' at the top of {}/: move it into a subsystem folder",
            parts[0]
        )
    })
}

/// Rules 2 and 4: tooling folders hold subsystems, and no config sits loose or in docs/.
fn rule_tooling(files: &[&str], rows: &[String]) -> Vec<String> {
    let cfg = Ere::icase(CONFIG_RE);
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for f in files.iter().filter(|f| !f.is_empty()) {
        if f.starts_with("scripts/") || f.starts_with("tools/") {
            out.extend(tooling_gap(f, rows, &cfg, &mut seen));
        } else if f.starts_with("docs/") && cfg.is_match(f) {
            out.push(format!(
                "config file '{f}' under the docs folder: move it to config/<topic>/"
            ));
        }
    }
    out
}

/// Every gap of the tree `files` against the table `rows`, in the order the rules run.
fn gaps(files: &[&str], rows: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    if rows.is_empty() {
        out.push("no layout table: docs/architecture.md has no '## Layout' table with backticked paths in its first column".to_string());
    }
    out.extend(rule_tops(files, rows));
    out.extend(rule_rows(files, rows));
    out.extend(rule_tooling(files, rows));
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
    let at_root = git(repo, &["rev-parse", "--show-prefix"])
        .is_none_or(|p| p.trim_end().is_empty())
        && git(repo, &["rev-parse", "--git-dir"]).is_some();
    if !at_root {
        eprintln!("{TOOL}: {repo} is not the root of a git repo");
        return Err(2);
    }
    let (files, arch) = match rev {
        Some(r) => (
            git(
                repo,
                &[
                    "-c",
                    "core.quotepath=off",
                    "ls-tree",
                    "-r",
                    "--name-only",
                    "--full-tree",
                    r,
                ],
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
    use std::process::Command;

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
        let r =
            rows("| `src/` | c |\n| `scripts/` | s |\n| `scripts/ci/` | ci |\n| `docs/` | d |\n");
        let files = [
            "src/a.rs",
            "scripts/ci/run.sh",
            "scripts/README.md",
            "docs/a.md",
        ];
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
            assert!(fleet_base::output(&mut cmd).unwrap().status.success());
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
