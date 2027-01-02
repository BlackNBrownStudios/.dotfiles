//! The helpers a Check cell calls (`.local/src/docs/stages.md`, "Requirements"), each run as
//! `project-stage-check --helper <name> <arg>...` by the one-line shell function judge.rs defines for
//! it, so the predicate stays shell and every rule lives here. The doc helpers read the project's docs
//! folder, the repo helpers the repo root, both at DOC_REF when it is set (the default branch the
//! checkout lands on, or the mirror's ref), else the working tree. REPO, DOC_REF and DOC_SUB come in
//! the environment, as the predicate has them.

use crate::registry;
use crate::release_state::{scope, version};
use fleet_base::call::put;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

/// Every helper name, one shell function each.
pub(super) const NAMES: [&str; 10] = [
    "doc",
    "doc_text",
    "doc_files",
    "doc_grep",
    "budget",
    "repo_files",
    "repo_text",
    "repo_grep",
    "project_release_version",
    "project_version_owner",
];

/// Run the helper ARGS names; its exit code.
pub(super) fn run(args: &[String]) -> i32 {
    let Some((name, rest)) = args.split_first() else {
        return 2;
    };
    let rest: Vec<&str> = rest.iter().map(String::as_str).collect();
    let one = rest.first().copied().unwrap_or("");
    let t = Tree {
        repo: fleet_base::var("REPO"),
        doc_ref: fleet_base::var("DOC_REF"),
        doc_sub: fleet_base::var("DOC_SUB"),
    };
    match name.as_str() {
        "doc" => t.doc(&rest),
        "doc_text" => t.doc_text(one),
        "doc_files" => t.doc_files(),
        "doc_grep" => t.doc_grep(&rest),
        "budget" => budget(one),
        "repo_files" => t.repo_files(),
        "repo_text" => t.repo_text(one),
        "repo_grep" => t.repo_grep(&rest),
        "project_release_version" => release_version(one),
        "project_version_owner" => version_owner(&rest),
        _ => 2,
    }
}

/// The tree a predicate reads.
struct Tree {
    repo: String,
    doc_ref: String,
    doc_sub: String,
}

impl Tree {
    /// The docs folder on disk: `<repo>/<docs>`, `.` with no repo.
    fn doc_dir(&self) -> String {
        match (self.repo.as_str(), self.doc_sub.as_str()) {
            ("", _) => ".".into(),
            (r, "") => r.into(),
            (r, s) => format!("{r}/{s}"),
        }
    }

    /// A docs-relative path from the repo root.
    fn doc_path(&self, p: &str) -> String {
        if self.doc_sub.is_empty() {
            p.into()
        } else {
            format!("{}/{p}", self.doc_sub)
        }
    }

    fn git(&self) -> Command {
        let mut c = agent_core::forge::remote::git_cmd(&self.repo, &[]);
        c.stdin(Stdio::null());
        c
    }

    /// `doc <path>...`: 0 when each file exists.
    fn doc(&self, paths: &[&str]) -> i32 {
        let has = |p: &&str| {
            if self.doc_ref.is_empty() {
                Path::new(&format!("{}/{p}", self.doc_dir())).is_file()
            } else {
                let at = format!("{}:{}", self.doc_ref, self.doc_path(p));
                rc(self
                    .git()
                    .args(["cat-file", "-e", &at])
                    .stderr(Stdio::null()))
                    == 0
            }
        };
        i32::from(!paths.iter().all(has))
    }

    /// `doc_text <path>`: prints it.
    fn doc_text(&self, p: &str) -> i32 {
        if self.doc_ref.is_empty() {
            return cat(&format!("{}/{p}", self.doc_dir()), true);
        }
        let at = format!("{}:{}", self.doc_ref, self.doc_path(p));
        rc(self.git().args(["show", &at]))
    }

    /// `doc_files`: every tracked file under the docs folder, docs-relative.
    fn doc_files(&self) -> i32 {
        if self.doc_ref.is_empty() {
            return listed(Path::new(&self.doc_dir()));
        }
        let mut c = self.git();
        c.args([
            "ls-tree",
            "-r",
            "--name-only",
            "--full-tree",
            &self.doc_ref,
            "--",
        ]);
        if !self.doc_sub.is_empty() {
            c.arg(&self.doc_sub);
        }
        let (_, out) = fleet_base::code_and_out(&mut c);
        let pre = format!("{}/", self.doc_sub);
        let text: String = out
            .lines()
            .map(|l| format!("{}\n", l.strip_prefix(pre.as_str()).unwrap_or(l)))
            .collect();
        put(&text);
        0
    }

    /// `doc_grep <ERE> <path>...`: 0 on a case-insensitive match in the `.md` files of those paths.
    fn doc_grep(&self, args: &[&str]) -> i32 {
        let (pat, paths) = args.split_first().unwrap_or((&"", &[]));
        if self.doc_ref.is_empty() {
            let mut c = Command::new("grep");
            c.args(["-rqiE", "--include=*.md", "-e", pat, "--"])
                .args(paths)
                .current_dir(self.doc_dir())
                .stdin(Stdio::null());
            return rc(&mut c);
        }
        // A pathspec `*` crosses `/`, so `<dir>/*.md` is every doc under it, as --include is above.
        let specs: Vec<String> = paths
            .iter()
            .map(|p| {
                if p.ends_with(".md") {
                    self.doc_path(p)
                } else {
                    format!("{}/*.md", self.doc_path(p))
                }
            })
            .collect();
        rc(self
            .git()
            .args(["grep", "-qiE", "-e", pat, &self.doc_ref, "--"])
            .args(&specs))
    }

    /// `repo_files`: every file on the tree, from the repo root; 1 with no repo.
    fn repo_files(&self) -> i32 {
        if self.repo.is_empty() {
            return 1;
        }
        if self.doc_ref.is_empty() {
            return listed(Path::new(&self.repo));
        }
        let ls = ["ls-tree", "-r", "--name-only", "--full-tree", &self.doc_ref];
        rc(self.git().args(ls))
    }

    /// `repo_text <path>`: prints it; 1 with no repo.
    fn repo_text(&self, p: &str) -> i32 {
        if self.repo.is_empty() {
            return 1;
        }
        if self.doc_ref.is_empty() {
            return cat(&format!("{}/{p}", self.repo), false);
        }
        let at = format!("{}:{p}", self.doc_ref);
        rc(self.git().args(["show", &at]).stderr(Stdio::null()))
    }

    /// `repo_grep <ERE> <path>...`: 0 on a case-insensitive match under those pathspecs; 1 with no repo.
    fn repo_grep(&self, args: &[&str]) -> i32 {
        if self.repo.is_empty() {
            return 1;
        }
        let (pat, paths) = args.split_first().unwrap_or((&"", &[]));
        let mut c = if self.doc_ref.is_empty() {
            let mut g = Command::new("grep");
            g.args(["-rqiE", "-e", pat, "--"])
                .current_dir(&self.repo)
                .stdin(Stdio::null());
            g
        } else {
            let mut g = self.git();
            g.args(["grep", "-qiE", "-e", pat, &self.doc_ref, "--"]);
            g
        };
        rc(c.args(paths).stderr(Stdio::null()))
    }
}

/// A command's exit code, 1 when it could not start (a missing folder as its cwd, as a failed `cd`).
fn rc(c: &mut Command) -> i32 {
    fleet_base::status(c).map_or(1, fleet_base::rc_of)
}

/// `cat <path>`: 1 when it cannot be read, said on stderr when `say`.
fn cat(path: &str, say: bool) -> i32 {
    match std::fs::read(path) {
        Ok(b) => {
            let _ = std::io::stdout().write_all(&b);
            0
        }
        Err(e) => {
            if say {
                eprintln!("{path}: {e}");
            }
            1
        }
    }
}

/// Every file in DIR's work tree, git's tracked and untracked-not-ignored, else every file under it
/// but `.git`, each relative to DIR.
fn listed(dir: &Path) -> i32 {
    let mut git = agent_core::forge::remote::git_cmd(
        "",
        &["ls-files", "--cached", "--others", "--exclude-standard"],
    );
    git.current_dir(dir)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    let (code, out) = fleet_base::code_and_out(&mut git);
    if code == 0 {
        put(&out);
        return 0;
    }
    rc(Command::new("find")
        .args([
            ".", "-type", "f", "-not", "-path", "./.git/*", "-printf", "%P\\n",
        ])
        .current_dir(dir)
        .stdin(Stdio::null()))
}

/// `budget <global|repo|memory>`: the context budget in bytes ([`context_budget`]).
fn budget(kind: &str) -> i32 {
    let Some(vals) = context_budget(kind) else {
        return 2;
    };
    put(&vals.iter().map(|v| format!("{v}\n")).collect::<String>());
    0
}

/// Each `CONTEXT_BUDGET_<KIND>=` value in `.config/context-budget/budget.conf` of this binary's
/// checkout, the one home of those numbers (read here and by `agent-core context-guard`); None when
/// the file cannot be read.
pub fn context_budget(kind: &str) -> Option<Vec<String>> {
    let conf = fleet_base::checkout::local()
        .map(|l| l.join("../.config/context-budget/budget.conf"))
        .ok()?;
    let text = std::fs::read_to_string(conf).ok()?;
    let key = format!("CONTEXT_BUDGET_{}=", kind.to_uppercase());
    Some(
        text.lines()
            .filter_map(|l| l.strip_prefix(key.as_str()))
            .map(str::to_string)
            .collect(),
    )
}

/// `project_release_version <project>`: `v<version>` of its newest shipped tag, else nothing.
fn release_version(proj: &str) -> i32 {
    if let Some(reg) = registry() {
        put(&version::shipped(&reg, proj));
    }
    0
}

/// `project_version_owner <project> [shipped] [parent]`: tag, parent, unread or sheet.
fn version_owner(args: &[&str]) -> i32 {
    let Some(reg) = registry() else {
        return 1;
    };
    let proj = args.first().copied().unwrap_or("");
    let shipped = match args.get(1) {
        Some(s) => s.to_string(),
        None => version::shipped(&reg, proj),
    };
    let parented = args.get(2).is_some_and(|p| !p.is_empty());
    let word = match version::owner(&reg, &scope::cut_rows(), proj, &shipped, parented) {
        version::Owner::Tag => "tag",
        version::Owner::Parent => "parent",
        version::Owner::Unread => "unread",
        version::Owner::Sheet => "sheet",
    };
    put(&format!("{word}\n"));
    0
}
