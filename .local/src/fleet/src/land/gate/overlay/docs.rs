//! A public PR that deletes a command, a file or a function that a doc in either dotfiles repo still names is red
//! until the doc stops naming it (ar-12484). Why: #7368 deleted canary_top_up while private QUEUE.md still named it,
//! and a session read such stale text as fact (2026-12-30). A name is a `.local/bin` command the landing deletes
//! (`calls::changed`), the path of a file it deletes (and its tail from its tool's directory, or its own name when that
//! name is the tool's own coinage, each when no file left in either tree has it), or a Rust, Python or shell function
//! whose definition it removes. A shared name (`run.sh`, `mod.rs`) is no file name: docs name other repos' run.sh too,
//! and one blocked #7554 for deleting `skill-drift/lib/run.sh` (ar-12879). A name counts at a pair only when neither tree
//! still has it: no `.local/bin` entry, no file at the path, the word in no file but a doc. A doc is a tracked `.md`
//! file outside fixtures and builds, less `CHANGELOG.md`, which records history; it names a name in a code span or a
//! fenced block, where docs put code. Prose is not read, so a doc that describes deleted code in words passes.

use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::path::Path;
use std::process::Command;

use super::calls::{lost, LIB};
use super::{cut, die, fail, git, run, Gate};

/// What the landing deletes besides `.local/bin` commands: file paths, and functions whose definitions go.
#[derive(Debug, Default)]
pub(super) struct Gone {
    paths: Vec<String>,
    fns: Vec<String>,
}

/// Directories that hold tools rather than name one: a deleted file's tool is a directory below them.
const ROOTS: [&str; 4] = ["src", "bin", "lib", "skills"];

/// Directories whose `.md` files are fixtures or build output, not docs.
const NOT_DOCS: [&str; 4] = ["fixtures", "target", "node_modules", "vendor"];

/// The files and the function definitions BASE has and HEAD does not, in the repo at DIR. A definition HEAD adds back
/// (a function moved to another file) is no deletion.
// gate: none
pub(super) fn gone(dir: &str, base: &str, head: &str) -> Gate<Gone> {
    let diff = |args: &[&str]| {
        let all = [
            &["-C", dir, "diff", "--no-renames"][..],
            args,
            &[base, head][..],
        ]
        .concat();
        // gate: none
        git(&all).or_else(|e| {
            fail(
                "overlay",
                format!("reading what {} deletes: {e}", cut(head)),
            )
        })
    };
    let paths = diff(&["--name-only", "--diff-filter=D"])?;
    let patch = diff(&["-U0", "--no-color"])?;
    let defs = |sign: &str| -> BTreeSet<String> {
        patch
            .lines()
            .filter(|l| l.starts_with(sign) && !l.starts_with(&sign.repeat(3)))
            .filter_map(|l| def(&l[1..]))
            .collect()
    };
    let added = defs("+");
    Ok(Gone {
        paths: paths.lines().map(str::to_string).collect(),
        fns: defs("-")
            .into_iter()
            .filter(|f| !added.contains(f))
            .collect(),
    })
}

/// The function LINE defines: `fn NAME`, `def NAME` or `function NAME` after any visibility or qualifier, or a shell
/// `NAME() {`.
fn def(line: &str) -> Option<String> {
    let qualifier =
        |w: &&str| w.starts_with("pub(") || matches!(*w, "pub" | "async" | "const" | "unsafe");
    let mut words = line.split_whitespace().skip_while(qualifier);
    let first = words.next()?;
    let raw = match first {
        "fn" | "def" | "function" => words.next()?,
        w if w.contains("()") && line.trim_end().ends_with('{') => w,
        _ => return None,
    };
    let name: String = raw.chars().take_while(|c| part(*c) && *c != '.').collect();
    (name.len() > 2).then_some(name)
}

/// Whether NAME, a command or a file name, is one a doc writes only to mean it: a bare word (`run`, `status`,
/// `config`) also reads as a shell word or prose in a span, while a name with a `-`, `_` or `.` does not.
fn distinct(name: &str) -> bool {
    name.contains(['-', '_', '.'])
}

/// A character of a name: a command, a function or a path.
fn part(c: char) -> bool {
    c.is_ascii_alphanumeric() || "_.-/".contains(c)
}

/// One red for each line of a doc in the public checkout PUBLIC or the private one PRIVATE that names what neither tree
/// has any more of GONE or the `.local/bin` names CHANGED. A red names the doc and the line, so the refusal says which
/// mention to drop. A tree that cannot be read refuses: a scan that saw no doc would pass the deletion unchecked.
// gate: none
pub(super) fn named(
    public: &Path,
    private: &Path,
    gone: &Gone,
    changed: &[String],
) -> Gate<Vec<String>> {
    // A bare command name counts only when it is a word no doc uses otherwise (`agentctl-inbox-triage`, not `status`);
    // a plain one is read by its `.local/bin` path, which `gone` lists, and so is every file of LIB.
    let mut names: BTreeSet<String> = lost(public, private, changed)
        .into_iter()
        .filter(|p| !p.starts_with(LIB))
        .map(|p| p.rsplit('/').next().unwrap_or(p))
        .filter(|n| distinct(n))
        .map(str::to_string)
        .collect();
    names.extend(lost_files(public, private, &gone.paths)?);
    names.extend(lost_fns(public, private, &gone.fns)?);
    let mut out = Vec::new();
    if names.is_empty() {
        return Ok(out);
    }
    for (side, tree) in [("public", public), ("private", private)] {
        for rel in docs(tree)? {
            let text = match std::fs::read_to_string(tree.join(&rel)) {
                Ok(text) => text,
                Err(e) if matches!(e.kind(), ErrorKind::InvalidData | ErrorKind::NotFound) => {
                    continue
                }
                // gate: none
                Err(e) => return fail("overlay", format!("reading {side} {rel}: {e}")),
            };
            for (n, name) in mentions(&text, &names) {
                out.push(format!(
                    "docs: {side} {rel}:{n} names `{name}`, which this landing deletes"
                ));
            }
        }
    }
    Ok(out)
}

/// Refuses when NEW, the reds the landing of #PR adds, has a public doc's: that mention is this PR's to fix, and no
/// private PR can clear it.
pub(super) fn public(pr: &str, new: &[String]) -> Gate {
    let own: Vec<&str> = new
        .iter()
        .map(String::as_str)
        .filter(|r| r.starts_with("docs: public "))
        .collect();
    if own.is_empty() {
        return Ok(());
    }
    // gate: al-overlay-gate
    die(format!("overlay: #{pr} deletes what a public doc still names: {}; drop or update each mention in this PR, then re-run", own.join("; ")))
}

/// Of PATHS, each that neither tree has, with the other names [`names_of`] gives it.
// gate: none
fn lost_files(public: &Path, private: &Path, paths: &[String]) -> Gate<Vec<String>> {
    let lost: Vec<&String> = paths
        .iter()
        .filter(|p| {
            [public, private]
                .iter()
                .all(|t| t.join(p).symlink_metadata().is_err())
        })
        .collect();
    if lost.is_empty() {
        return Ok(Vec::new());
    }
    let mut left = String::new();
    for tree in [public, private] {
        let at = tree.display().to_string();
        // gate: none
        let files = git(&["-C", &at, "ls-files"])
            .or_else(|e| fail("overlay", format!("listing the files of {at}: {e}")))?;
        left.push_str(&files);
        left.push('\n');
    }
    let left: Vec<&str> = left.lines().filter(|f| !f.is_empty()).collect();
    Ok(lost.into_iter().flat_map(|p| names_of(p, &left)).collect())
}

/// The names a doc writes for the deleted file PATH: the path, its tail from its tool's directory (the nearest
/// [`distinct`] one below the root, `skill-drift/lib/run.sh`; else the first below the root dirs, `harvest/rows.py`),
/// and its file name when the stem is the tool's own coinage
/// (`canary_return.py`, never `run.sh` or `mod.rs`, which other tools and other repos also have). A tail or a file name
/// counts only when no file in LEFT, the files both trees still have, ends in it.
fn names_of(path: &str, left: &[&str]) -> Vec<String> {
    let taken = |tail: &str| {
        left.iter()
            .any(|f| *f == tail || f.ends_with(&format!("/{tail}")))
    };
    let mut out = vec![path.to_string()];
    let parts: Vec<&str> = path.split('/').collect();
    let file = parts[parts.len() - 1];
    let dirs = &parts[..parts.len() - 1];
    let root = dirs
        .iter()
        .take_while(|d| ROOTS.contains(d) || d.starts_with('.'))
        .count();
    let tool = dirs[root..]
        .iter()
        .rposition(|d| distinct(d))
        .map(|i| root + i)
        .or((root < dirs.len()).then_some(root));
    if let Some(i) = tool {
        let tail = parts[i..].join("/");
        if tail != path && !taken(&tail) {
            out.push(tail);
        }
    }
    if distinct(file.split('.').next().unwrap_or("")) && !taken(file) {
        out.push(file.to_string());
    }
    out
}

/// Of FNS, each that is a whole word of no tracked file but a doc in either tree.
// gate: none
fn lost_fns(public: &Path, private: &Path, fns: &[String]) -> Gate<BTreeSet<String>> {
    let mut left: BTreeSet<String> = fns.iter().cloned().collect();
    for tree in [public, private] {
        if left.is_empty() {
            break;
        }
        let mut cmd = Command::new("git");
        cmd.arg("-C")
            .arg(tree)
            .args(["grep", "-h", "-o", "-w", "-F", "-I"]);
        for f in &left {
            cmd.args(["-e", f.as_str()]);
        }
        cmd.args(["--", ".", ":(exclude)*.md"]);
        match run(&mut cmd) {
            (0, out, _) => out.lines().for_each(|w| {
                left.remove(w);
            }),
            (1, _, _) => {}
            // gate: none
            (_, _, err) => {
                return fail("overlay", format!("git grep in {}: {err}", tree.display()))
            }
        }
    }
    Ok(left)
}

/// The docs tracked in the checkout TREE, by path.
// gate: none
fn docs(tree: &Path) -> Gate<Vec<String>> {
    let at = tree.display().to_string();
    // gate: none
    let all = git(&["-C", &at, "ls-files", "--", "*.md"])
        .or_else(|e| fail("overlay", format!("listing the docs of {at}: {e}")))?;
    Ok(all
        .lines()
        .filter(|rel| {
            let mut dirs = rel.split('/');
            dirs.next_back() != Some("CHANGELOG.md") && !dirs.any(|d| NOT_DOCS.contains(&d))
        })
        .map(str::to_string)
        .collect())
}

/// Each line of TEXT, from 1, with each of NAMES it holds as a whole word, a path ending or a path in a code span or a
/// fenced block.
fn mentions(text: &str, names: &BTreeSet<String>) -> Vec<(usize, String)> {
    let mut fenced = false;
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            continue;
        }
        let spans: Vec<&str> = if fenced {
            vec![line]
        } else {
            line.split('`').skip(1).step_by(2).collect()
        };
        let mut found = BTreeSet::new();
        for word in spans.iter().flat_map(|s| s.split(|c| !part(c))) {
            let word = word.trim_end_matches('.');
            let ends =
                std::iter::once(word).chain(word.match_indices('/').map(|(j, _)| &word[j + 1..]));
            found.extend(ends.filter(|e| names.contains(*e)).map(str::to_string));
        }
        out.extend(found.into_iter().map(|name| (i + 1, name)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_definition_is_a_rust_python_or_shell_function_and_nothing_else() {
        assert_eq!(
            def("pub(super) fn canary_top_up(c: &Ctx) -> Gate {").as_deref(),
            Some("canary_top_up")
        );
        assert_eq!(
            def("    async fn run_once<T>(x: T) {").as_deref(),
            Some("run_once")
        );
        assert_eq!(
            def("def harvest_rows(path):").as_deref(),
            Some("harvest_rows")
        );
        assert_eq!(def("canary_queue() {").as_deref(), Some("canary_queue"));
        assert_eq!(def("publish() {").as_deref(), Some("publish"));
        assert_eq!(def("function bench_kpi {").as_deref(), Some("bench_kpi"));
        assert_eq!(def("    tweak: fn(&mut Conf),"), None);
        assert_eq!(def("let f = canary_top_up();"), None);
        assert_eq!(def("canary_top_up()"), None);
        assert_eq!(def("// fn in a comment"), None);
        assert_eq!(def("fn go() {"), None);
    }

    #[test]
    fn a_bare_word_is_no_name_a_doc_can_be_held_to() {
        // Review of ar-12484: deleting .local/bin/status must not read `git status` in a doc as its mention.
        assert!(!distinct("status"));
        assert!(!distinct("config"));
        assert!(distinct("agentctl-inbox-triage"));
        assert!(distinct("canary_return.py"));
    }

    #[test]
    fn a_shared_file_name_is_read_by_its_path_and_a_coined_one_by_its_name() {
        // ar-12879: #7554 deleted skill-drift/lib/run.sh, and docs naming another repo's run.sh blocked it.
        let left = [".claude/skills/x/lib/run.sh"];
        let names: BTreeSet<String> = names_of(".local/src/skill-drift/lib/run.sh", &left)
            .into_iter()
            .collect();
        assert_eq!(
            names,
            [
                ".local/src/skill-drift/lib/run.sh",
                "skill-drift/lib/run.sh"
            ]
            .map(str::to_string)
            .into()
        );
        let other = "Run `scripts/run.sh` in the playground, or `run.sh --headless`.\n";
        assert_eq!(mentions(other, &names), vec![]);
        let own =
            "See `~/.dotfiles/.local/src/skill-drift/lib/run.sh`.\n`skill-drift/lib/run.sh` too.\n";
        assert_eq!(
            mentions(own, &names)
                .into_iter()
                .map(|(n, _)| n)
                .collect::<BTreeSet<_>>(),
            [1, 2].into()
        );
    }

    #[test]
    fn a_file_is_named_by_its_tool_tail_and_a_coined_name_unless_a_left_file_shares_it() {
        let left = [".local/src/fleet/src/main.rs"];
        assert_eq!(
            names_of(".local/src/x/canary_return.py", &left),
            vec![
                ".local/src/x/canary_return.py",
                "x/canary_return.py",
                "canary_return.py"
            ]
        );
        // Review of ar-12879: a plain tool dir still names its file.
        assert_eq!(
            names_of(".local/src/harvest/rows.py", &left),
            vec![".local/src/harvest/rows.py", "harvest/rows.py"]
        );
        assert_eq!(
            names_of(".local/bin/run.sh", &left),
            vec![".local/bin/run.sh"]
        );
        assert_eq!(
            names_of(
                ".local/src/x/lib/canary_return.py",
                &[".config/y/canary_return.py"]
            ),
            vec![
                ".local/src/x/lib/canary_return.py",
                "x/lib/canary_return.py"
            ]
        );
        assert_eq!(
            names_of(
                ".local/src/skill-drift/lib/run.sh",
                &[".claude/skills/skill-drift/lib/run.sh"]
            ),
            vec![".local/src/skill-drift/lib/run.sh"]
        );
    }

    #[test]
    fn a_doc_names_a_name_in_a_code_span_or_a_fence_never_in_prose() {
        let names: BTreeSet<String> = [
            "canary_top_up",
            ".local/src/x/canary_return.py",
            "canary_return.py",
            "tool",
        ]
        .map(str::to_string)
        .into();
        let doc = "canary_top_up in prose is not read\n\
                   Run `canary_top_up()` nightly.\n\
                   See `~/.dotfiles/.local/src/x/canary_return.py:12`.\n\
                   `lib/canary_return.py` and `tool --watch`.\n\
                   `canary_top_up_old` and `toolbox` are other names.\n\
                   ```\n\
                   tool --backlog\n\
                   ```\n\
                   tool after the fence\n";
        let got = mentions(doc, &names);
        let want: Vec<(usize, String)> = vec![
            (2, "canary_top_up".into()),
            (3, ".local/src/x/canary_return.py".into()),
            (3, "canary_return.py".into()),
            (4, "canary_return.py".into()),
            (4, "tool".into()),
            (7, "tool".into()),
        ];
        assert_eq!(got, want);
    }
}
