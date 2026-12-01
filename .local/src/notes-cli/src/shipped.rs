//! Which release a closed row shipped in: the first tag of the project's release family that
//! contains the row's `commit:`. A tag closing a version (`notes projects --release --tag`, with
//! `--checkout` and `--family`, which `notes-roll` passes) freezes each closed row under that tag,
//! never under whatever version was open when the row closed (`stages.md`, "Versions"). A row
//! with no `commit:` reads the merge of the PR it names from `--merges` (the PR store's).

use crate::md;
use crate::sheet::V;
use anyhow::{Context, Result};
use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::path::{Path, PathBuf};

/// A project's checkout, its repo name (lowercase, from `origin`, else the directory), its
/// release tags, `(version, tag name)` lowest first, and the merge commit of each merged PR.
pub(crate) struct Family {
    repo: PathBuf,
    name: String,
    tags: Vec<(V, String)>,
    merges: HashMap<u64, String>,
}

/// Where a commit shipped. Ordered by when: a row whose PRs shipped in two places shipped at
/// the later one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Shipped {
    /// The lowest release tag of the family that contains it.
    In(V),
    /// This repo's, but no release tag contains it yet.
    Untagged,
    /// Not a commit of this repo: a row whose PR landed in another one.
    Elsewhere,
}

fn git(repo: &Path, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The last path segment of a repo URL or `owner/repo`, lowercase and without `.git`.
fn repo_name(s: &str) -> String {
    let s = s.trim().trim_end_matches('/').trim_end_matches(".git");
    s.rsplit(['/', ':']).next().unwrap_or(s).to_lowercase()
}

impl Family {
    /// Read `file`: one `vX.Y.Z<TAB><tag name>` line per release tag of the family, for the
    /// checkout `repo`, which must be a git work tree; and `merges`, one `<PR number><TAB><merge
    /// SHA>` line per merged PR of the repo.
    pub(crate) fn load(repo: &Path, file: &Path, merges: Option<&Path>) -> Result<Self> {
        git(repo, &["rev-parse", "--git-dir"])
            .with_context(|| format!("--checkout {} is not a git checkout", repo.display()))?;
        let name = git(repo, &["remote", "get-url", "origin"])
            .map(|u| repo_name(&u))
            .unwrap_or_else(|| repo_name(&repo.to_string_lossy()));
        let text = std::fs::read_to_string(file)
            .with_context(|| format!("--family {}", file.display()))?;
        let mut tags: Vec<(V, String)> = text
            .lines()
            .filter_map(|l| {
                let (v, name) = l.split_once('\t')?;
                Some((
                    crate::projects::parse_version(v.trim())?,
                    name.trim().to_string(),
                ))
            })
            .collect();
        tags.sort();
        let merges = match merges {
            None => HashMap::new(),
            Some(m) => std::fs::read_to_string(m)
                .with_context(|| format!("--merges {}", m.display()))?
                .lines()
                .filter_map(|l| {
                    let (n, sha) = l.split_once('\t')?;
                    let sha = sha.trim();
                    if !is_sha(sha) {
                        return None;
                    }
                    Some((n.trim().parse().ok()?, sha.to_string()))
                })
                .collect(),
        };
        Ok(Self {
            repo: repo.to_path_buf(),
            name,
            tags,
            merges,
        })
    }

    pub(crate) fn has(&self, v: V) -> bool {
        self.tags.iter().any(|(t, _)| *t == v)
    }

    /// The first release tag containing `commit`, the row's merge in the repo its PR names
    /// (`pr_repo`, `None` when the row names none). Another repo's merge is `Elsewhere`, even
    /// when the checkout has fetched it: no tag of this repo ever holds it. `git tag --contains`
    /// fails on a commit the checkout does not have, and this repo's is a merge no fetched tag
    /// holds yet (the roll fetches tags only), so it waits as `Untagged`. Why: the playground's
    /// checkout fetches unity-core, whose rows read as untagged and waited forever (ar-5591).
    pub(crate) fn shipped(&self, commit: &str, pr_repo: Option<&str>) -> Shipped {
        if pr_repo.is_some_and(|r| repo_name(r) != self.name) {
            return Shipped::Elsewhere;
        }
        let Some(names) = git(&self.repo, &["tag", "--contains", commit]) else {
            return Shipped::Untagged;
        };
        let names: Vec<&str> = names.lines().map(str::trim).collect();
        self.tags
            .iter()
            .find(|(_, n)| names.contains(&n.as_str()))
            .map_or(Shipped::Untagged, |(v, _)| Shipped::In(*v))
    }

    /// Where the closed row `line` shipped: by its `commit:`, else by the merges of the PRs it
    /// names in this repo (a bare `pr:<n>` is this repo's, as the release check reads it), the
    /// last of them, since the row shipped once all of them had. `None` for a row with neither,
    /// or one of whose PRs never merged: it freezes where it is, and the check names it.
    pub(crate) fn row(&self, line: &str) -> Option<Shipped> {
        let refs = md::pr_refs(line);
        let own = |r: &String| {
            r.split_once('#')
                .is_none_or(|(repo, _)| repo_name(repo) == self.name)
        };
        if let Some(c) = commit_of(line) {
            // A row naming this repo among others is this repo's: its commit is that PR's merge.
            let repo = if refs.iter().any(|r| r.contains('#') && own(r)) {
                None
            } else {
                pr_repo(line)
            };
            return Some(self.shipped(&c, repo.as_deref()));
        }
        let mut at = None;
        for r in refs.iter().filter(|r| own(r)) {
            let n = r.rsplit('#').next().unwrap_or(r);
            let sha = self.merges.get(&n.parse().ok()?)?;
            at = at.max(Some(self.shipped(sha, None)));
        }
        at
    }
}

/// Where a closed row goes when `tag` closes its version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    /// It freezes with `tag`: shipped in it, in another repo, or nothing says where.
    Stays,
    /// An earlier tag with a frozen note shipped it. An earlier tag with no note is history
    /// nobody recorded, so its rows stay.
    Earlier(V),
    /// A later tag or none holds it yet: it waits for the next version's tag.
    Waits,
}

/// [`Place`] of a row that shipped `at` ([`Family::row`]), for the release `tag`.
pub(crate) fn place(at: Option<Shipped>, tag: V, has_note: impl Fn(V) -> bool) -> Place {
    match at {
        Some(Shipped::In(v)) if v < tag && has_note(v) => Place::Earlier(v),
        Some(Shipped::In(v)) if v > tag => Place::Waits,
        Some(Shipped::Untagged) => Place::Waits,
        _ => Place::Stays,
    }
}

/// The closed rows of one lane after [`sort`]: `content` without the rows an earlier tag
/// shipped, those rows by the tag, and how many were aimed at the next version to wait for theirs.
#[derive(Debug, Default)]
pub(crate) struct Sorted {
    pub(crate) content: String,
    pub(crate) earlier: BTreeMap<V, Vec<Vec<String>>>,
    pub(crate) waiting: usize,
}

/// Sort the closed rows at `ranges` of `content` (each a row and the lines indented under it)
/// for the release `tag`, by where each row shipped (`shipped`, [`Family::row`]) and its
/// [`place`]: a row an earlier tag shipped is cut out and returned, to go to that tag's note,
/// and a row that waits is retagged `#<next>`.
pub(crate) fn sort(
    content: &str,
    ranges: &[Range<usize>],
    tag: V,
    next: V,
    shipped: impl Fn(&str) -> Option<Shipped>,
    has_note: impl Fn(V) -> bool,
) -> Sorted {
    let mut lines: Vec<String> = content.lines().map(str::to_string).collect();
    let mut out = Sorted::default();
    let mut cut: Vec<Range<usize>> = Vec::new();
    for r in ranges {
        match place(shipped(&lines[r.start]), tag, &has_note) {
            Place::Earlier(v) => {
                out.earlier
                    .entry(v)
                    .or_default()
                    .push(lines[r.clone()].to_vec());
                cut.push(r.clone());
            }
            Place::Waits => out.waiting += aim(&mut lines[r.start], next),
            Place::Stays => {}
        }
    }
    let kept: Vec<&str> = lines
        .iter()
        .enumerate()
        .filter(|(i, _)| !cut.iter().any(|r| r.contains(i)))
        .map(|(_, l)| l.as_str())
        .collect();
    out.content = if kept.len() == lines.len() && out.waiting == 0 {
        content.to_string()
    } else {
        format!("{}\n", kept.join("\n"))
    };
    out
}

fn aim(line: &mut String, next: V) -> usize {
    *line = crate::project_sweep::retag(line.trim_end(), next, true).0;
    1
}

/// The `commit:<sha>` a closed row's marker carries (agent-land's proof stamp), only when it is
/// a hex SHA of 7 or more digits, so nothing else reaches git as an argument.
pub(crate) fn commit_of(line: &str) -> Option<String> {
    md::marker_of(line)?
        .split_whitespace()
        .find_map(|t| t.strip_prefix("commit:"))
        .map(|c| c.trim_end_matches([')', ',', ';', ':', '.']).to_string())
        .filter(|c| is_sha(c))
}

/// A hex SHA of 7 or more digits: the only value read from a row or a file that reaches git.
fn is_sha(c: &str) -> bool {
    c.len() >= 7 && c.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The repo of the first `pr:<repo>#<n>` the row's marker names; `None` for a bare `pr:<n>`.
pub(crate) fn pr_repo(line: &str) -> Option<String> {
    md::pr_refs(line)
        .iter()
        .find_map(|r| r.split_once('#').map(|(repo, _)| repo.to_string()))
}

/// A scratch repo at `root` with three commits: the first tagged `app-v1.0.0` (and `v9.0.0`,
/// another family's), the second `app-v1.1.0`, the third untagged; and `root/family.tsv`
/// naming the `app-v*` family. Returns the three SHAs.
#[cfg(test)]
pub(crate) fn test_repo(root: &Path) -> [String; 3] {
    let _ = std::fs::remove_dir_all(root);
    std::fs::create_dir_all(root).unwrap();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(["-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    git(&["init", "-q"]);
    let commit = |m: &str| {
        git(&["commit", "-q", "--allow-empty", "-m", m]);
        git(&["rev-parse", "HEAD"])
    };
    let one = commit("one");
    git(&["tag", "app-v1.0.0"]);
    git(&["tag", "v9.0.0"]);
    let two = commit("two");
    git(&["tag", "app-v1.1.0"]);
    let three = commit("three");
    std::fs::write(
        root.join("family.tsv"),
        "v1.1.0\tapp-v1.1.0\nv1.0.0\tapp-v1.0.0\n",
    )
    .unwrap();
    [one, two, three]
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHEET: &str = "# demo\nVersion: v1.2.0\n\n## Tasks\n\
        - [x] feat(a): in this tag <!-- id:a commit:aaaaaaa -->\n\
        - [x] feat(b): an earlier tag <!-- id:b commit:bbbbbbb -->\n  - [x] its child\n\
        - [x] feat(c): no tag yet <!-- id:c commit:ccccccc -->\n\
        - [x] feat(d): another repo <!-- id:d commit:ddddddd -->\n\
        - [x] feat(e): no commit <!-- id:e pr:5 -->\n\
        - [x] feat(f): a tag with no note <!-- id:f commit:fffffff -->\n";

    fn where_(line: &str) -> Option<Shipped> {
        Some(match commit_of(line)?.as_str() {
            "aaaaaaa" => Shipped::In((1, 2, 0)),
            "bbbbbbb" => Shipped::In((1, 1, 0)),
            "fffffff" => Shipped::In((1, 0, 0)),
            "ccccccc" => Shipped::Untagged,
            _ => Shipped::Elsewhere,
        })
    }

    #[test]
    fn a_row_goes_to_the_first_tag_containing_its_commit() {
        let ranges = crate::project_tasks::done_rows(SHEET);
        let s = sort(SHEET, &ranges, (1, 2, 0), (1, 2, 1), where_, |v| {
            v == (1, 1, 0)
        });
        // The earlier tag takes the row with its child, and the sheet loses both.
        assert_eq!(
            s.earlier.get(&(1, 1, 0)).unwrap(),
            &vec![vec![
                "- [x] feat(b): an earlier tag <!-- id:b commit:bbbbbbb -->".to_string(),
                "  - [x] its child".to_string()
            ]]
        );
        assert!(!s.content.contains("feat(b)"), "{}", s.content);
        assert!(!s.content.contains("its child"), "{}", s.content);
        // A merge no tag holds yet waits for the next version's tag.
        assert_eq!(s.waiting, 1);
        assert!(
            s.content.contains("feat(c): no tag yet #v1.2.1 <!--"),
            "{}",
            s.content
        );
        // NEGATIVE CONTROL: the rows this tag shipped, another repo's, one with no commit and
        // one whose tag has no note are left exactly as they were.
        for row in ["feat(a)", "feat(d)", "feat(e)", "feat(f)"] {
            let l = s.content.lines().find(|l| l.contains(row)).unwrap();
            assert!(SHEET.contains(l), "{row} changed: {l}");
        }
    }

    #[test]
    fn nothing_to_sort_leaves_the_content_byte_for_byte() {
        let sheet = "# demo\n## Tasks\n- [x] a <!-- commit:aaaaaaa -->";
        let ranges = crate::project_tasks::done_rows(sheet);
        let s = sort(sheet, &ranges, (1, 2, 0), (1, 2, 1), where_, |_| true);
        assert_eq!(s.content, sheet);
        assert!(s.earlier.is_empty());
    }

    #[test]
    fn the_family_reads_git_containment() {
        let root = std::env::temp_dir().join(format!("shipped-{}", std::process::id()));
        let [one, two, three] = test_repo(&root);
        let f = Family::load(&root, &root.join("family.tsv"), None).unwrap();
        assert!(f.has((1, 1, 0)) && !f.has((9, 0, 0)));
        assert_eq!(f.shipped(&one, None), Shipped::In((1, 0, 0)));
        assert_eq!(f.shipped(&two[..12], None), Shipped::In((1, 1, 0)));
        assert_eq!(f.shipped(&three, None), Shipped::Untagged);
        // A commit the checkout lacks: another repo's PR is elsewhere, but this repo's (or a
        // row naming no repo) is a merge no fetched tag holds yet, so it waits.
        let gone = "0123456789ab";
        assert_eq!(f.shipped(gone, Some("Owner/other")), Shipped::Elsewhere);
        let own = format!("Owner/shipped-{}", std::process::id());
        assert_eq!(f.shipped(gone, Some(&own)), Shipped::Untagged);
        assert_eq!(f.shipped(gone, None), Shipped::Untagged);
        // Another repo's merge the checkout has fetched (a second remote) is still elsewhere.
        assert_eq!(f.shipped(&three, Some("Owner/other")), Shipped::Elsewhere);
        // NEGATIVE CONTROL: a checkout that is not a git repo is refused, never read as
        // every row being elsewhere.
        assert!(Family::load(&root.join("missing"), &root.join("family.tsv"), None).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_row_with_no_commit_ships_where_its_prs_merged() {
        let root = std::env::temp_dir().join(format!("shipped-merges-{}", std::process::id()));
        let [one, two, three] = test_repo(&root);
        let merges = root.join("merges.tsv");
        std::fs::write(&merges, format!("1\t{one}\n2\t{two}\n3\t{three}\n4\t-h\n")).unwrap();
        let f = Family::load(&root, &root.join("family.tsv"), Some(&merges)).unwrap();
        let own = format!("Owner/shipped-merges-{}", std::process::id());
        assert_eq!(f.row("- [x] a <!-- pr:1 -->"), Some(Shipped::In((1, 0, 0))));
        assert_eq!(
            f.row(&format!("- [x] a <!-- pr:{own}#2 -->")),
            Some(Shipped::In((1, 1, 0)))
        );
        // A row of several PRs shipped once the last did; one no tag holds makes it wait.
        assert_eq!(
            f.row("- [x] a <!-- pr:1 pr:2 -->"),
            Some(Shipped::In((1, 1, 0)))
        );
        assert_eq!(f.row("- [x] a <!-- pr:2 pr:3 -->"), Some(Shipped::Untagged));
        // A row naming another repo first and this one after is this repo's.
        assert_eq!(
            f.row(&format!(
                "- [x] a <!-- pr:Owner/other#5 pr:{own}#3 commit:{one} -->"
            )),
            Some(Shipped::In((1, 0, 0)))
        );
        // The row's own commit stamp wins over its PRs' merges.
        assert_eq!(
            f.row(&format!("- [x] a <!-- pr:3 commit:{one} -->")),
            Some(Shipped::In((1, 0, 0)))
        );
        // NEGATIVE CONTROL: another repo's PR, a PR that never merged, and a merge line that
        // is not a SHA say nothing, so the row freezes where it is.
        assert_eq!(f.row("- [x] a <!-- pr:Owner/other#1 -->"), None);
        assert_eq!(f.row("- [x] a <!-- pr:9 -->"), None);
        assert_eq!(f.row("- [x] a <!-- pr:1 pr:9 -->"), None);
        assert_eq!(f.row("- [x] a <!-- pr:4 -->"), None);
        assert_eq!(f.row("- [x] a <!-- id:a -->"), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn only_a_hex_commit_and_a_named_repo_are_read_from_the_marker() {
        let row = "- [x] a <!-- pr:Owner/app#12 commit:0a1b2c3d4e5f -->";
        assert_eq!(commit_of(row).as_deref(), Some("0a1b2c3d4e5f"));
        assert_eq!(pr_repo(row).as_deref(), Some("Owner/app"));
        // NEGATIVE CONTROL: a hand-edited value never reaches git as an option, and a bare
        // PR number names no repo.
        assert_eq!(commit_of("- [x] a <!-- commit:-h -->"), None);
        assert_eq!(commit_of("- [x] a <!-- commit:abc -->"), None);
        assert_eq!(pr_repo("- [x] a <!-- pr:5 commit:0a1b2c3 -->"), None);
        assert_eq!(repo_name("git@github.com:Owner/App.git\n"), "app");
    }
}
