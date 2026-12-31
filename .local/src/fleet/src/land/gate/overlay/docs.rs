//! A public PR that deletes a command, a file or a function that a doc in either dotfiles repo still names is red
//! until the doc stops naming it (ar-12484). Why: #7368 deleted canary_top_up while private QUEUE.md still named it,
//! and a session read such stale text as fact (2026-12-30). A name is a `.local/bin` command the landing deletes
//! (`calls::changed`), the path of a file it deletes (or that file's own name, when no file left in either tree has
//! it), or a Rust, Python or shell function whose definition it removes. A name counts at a pair only when neither tree
//! still has it: no `.local/bin` entry, no file at the path, the word in no file but a doc. A doc is a tracked `.md`
//! file outside fixtures and builds, less `CHANGELOG.md`, which records history; it names a name in a code span or a
//! fenced block, where docs put code. Prose is not read, so a doc that describes deleted code in words passes.

use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::path::Path;
use std::process::Command;

use super::calls::lost;
use super::{cut, die, fail, git, run, Gate};

/// What the landing deletes besides `.local/bin` commands: file paths, and functions whose definitions go.
#[derive(Debug, Default)]
pub(super) struct Gone {
    paths: Vec<String>,
    fns: Vec<String>,
}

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
    // a plain one is read by its `.local/bin` path, which `gone` lists.
    let mut names: BTreeSet<String> = lost(public, private, changed)
        .into_iter()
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

/// Of PATHS, each that neither tree has, and its file name, when that is [`distinct`] and no file left in either tree
/// has it.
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
    let mut left = BTreeSet::new();
    for tree in [public, private] {
        let at = tree.display().to_string();
        // gate: none
        let files = git(&["-C", &at, "ls-files"])
            .or_else(|e| fail("overlay", format!("listing the files of {at}: {e}")))?;
        left.extend(
            files
                .lines()
                .map(|f| f.rsplit('/').next().unwrap_or(f).to_string()),
        );
    }
    let mut out = Vec::new();
    for p in lost {
        out.push(p.clone());
        let file = p.rsplit('/').next().unwrap_or(p);
        if distinct(file) && !left.contains(file) {
            out.push(file.to_string());
        }
    }
    Ok(out)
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
