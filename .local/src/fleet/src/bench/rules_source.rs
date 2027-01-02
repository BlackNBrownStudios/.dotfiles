//! Where a register row's rule text is, and whether the row's anchor is still in it
//! (`true`, `false` or `null` a row).
//!
//! `null` is a source with no checkout here (or a directory): its measure is not run either
//! (native/rules_run.rs). A file tracked in a git checkout is read at its tip, the HEAD of origin
//! or of the repo's one remote (home-config's only remote on a worker is forgejo), never the
//! checked-out branch's upstream, so text committed here and not yet merged reads `false` until it is.
//! A file deleted from a checkout here reads `false` too. An untracked or ignored file, or one outside
//! a checkout, is itself, and so is any file of a repo with no tip, as project-stage-check reads one
//! (stages.md).

use super::rules::{home_sub, text_or_empty};
use fleet_base::json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};

/// A git command in `dir` that ran, its stderr dropped.
fn run(dir: &Path, args: &[&str]) -> Option<Output> {
    let mut cmd = agent_core::forge::remote::git_cmd(dir, args);
    cmd.stderr(Stdio::null());
    fleet_base::output(&mut cmd).ok()
}

/// The stdout of a git command in `dir` that succeeded.
fn git(dir: &Path, args: &[&str]) -> Option<Vec<u8>> {
    run(dir, args)
        .filter(|o| o.status.success())
        .map(|o| o.stdout)
}

/// check-ignore's exit 1 only: it dies (128) on a path inside a submodule, which is not this
/// checkout's file.
fn not_ignored(top: &Path, rel: &str) -> bool {
    run(top, &["check-ignore", "-q", "--", rel]).is_some_and(|o| o.status.code() == Some(1))
}

fn line(dir: &Path, args: &[&str]) -> Option<String> {
    let out = git(dir, args)?;
    Some(String::from_utf8_lossy(&out).trim_end().to_string()).filter(|s| !s.is_empty())
}

/// The ref a checkout's tracked sources are read at, None for its working tree. A remote with no HEAD,
/// or several remotes and no origin, says so on stderr.
fn tip(top: &Path) -> Option<String> {
    let remotes = line(top, &["remote"])?;
    let names: Vec<&str> = remotes.lines().collect();
    let at = top.display();
    let remote = match names[..] {
        _ if names.contains(&"origin") => "origin",
        [one] => one,
        _ => {
            let all = names.join(", ");
            fleet_base::stream::err_line(&format!("fleet-bench rules: {at} has the remotes {all} and none is origin, so its working tree is read"));
            return None;
        }
    };
    let head = format!("refs/remotes/{remote}/HEAD");
    if git(top, &["rev-parse", "-q", "--verify", &head]).is_none() {
        fleet_base::stream::err_line(&format!("fleet-bench rules: {at} has {remote} but no {remote}/HEAD, so its working tree is read; git -C {at} remote set-head {remote} -a fixes it"));
        return None;
    }
    Some(format!("{remote}/HEAD"))
}

/// Where `path` leads, physically, whether or not it is there: a dangling stow link is followed into its
/// checkout, the longest part that exists is resolved and the rest is kept. None for a link loop.
fn resolve(path: &Path) -> Option<PathBuf> {
    let mut at = path.to_path_buf();
    let mut gone = Vec::new();
    let mut hops = 40;
    loop {
        if let Ok(mut real) = at.canonicalize() {
            real.extend(gone.iter().rev());
            return Some(real);
        }
        if let Ok(to) = at.read_link() {
            hops -= 1;
            if hops == 0 {
                return None;
            }
            at = at.parent()?.join(to);
        } else {
            gone.push(at.file_name()?.to_os_string());
            at = at.parent()?.to_path_buf();
        }
    }
}

/// The checkout `real` (a resolved path) is in, None outside one.
fn top_of(real: &Path) -> Option<PathBuf> {
    real.ancestors()
        .skip(1)
        .find(|d| d.is_dir())
        .and_then(|d| line(d, &["rev-parse", "--show-toplevel"]))
        .map(PathBuf::from)
}

/// The checkout the file at `path` is in, its links followed; None outside one.
pub(super) fn checkout(path: &str) -> Option<PathBuf> {
    resolve(Path::new(path)).as_deref().and_then(top_of)
}

/// The text of the source at `path`, None when it has no checkout here. `tips` keeps each checkout's
/// tip, so it is read, and warned about, once.
fn text(
    path: &str,
    tips: &mut HashMap<PathBuf, Option<String>>,
) -> Result<Option<Vec<u8>>, String> {
    let Some(real) = resolve(Path::new(path)).filter(|r| !r.is_dir()) else {
        return Ok(None);
    };
    if let Some(top) = top_of(&real) {
        let tip = tips.entry(top.clone()).or_insert_with(|| tip(&top)).clone();
        let rel = real.strip_prefix(&top).unwrap_or(&real).to_string_lossy();
        let at = tip.as_ref().map(|t| format!("{t}:{rel}"));
        let blob = at
            .as_deref()
            .filter(|at| line(&top, &["cat-file", "-t", at]).as_deref() == Some("blob"));
        if let Some(blob) = blob {
            return git(&top, &["cat-file", "blob", blob])
                .map(Some)
                .ok_or_else(|| {
                    format!("fleet-bench rules: cannot copy {path} from its origin tip")
                });
        }
        let tracked =
            tip.is_some() && git(&top, &["ls-files", "--error-unmatch", "--", &rel]).is_some();
        // Deleted: gone from disk, and either the repo's history knows it or its directory is here and
        // it is not ignored. Else it was never this checkout's: a per-machine file, or a nested
        // checkout not cloned.
        let deleted = || {
            !real.exists()
                && (real.parent().is_some_and(Path::is_dir) && not_ignored(&top, &rel)
                    || line(
                        &top,
                        &[
                            "log",
                            "-1",
                            "--format=%h",
                            tip.as_deref().unwrap_or("HEAD"),
                            "--",
                            &rel,
                        ],
                    )
                    .is_some())
        };
        if tracked || deleted() {
            return Ok(Some(Vec::new()));
        }
    }
    Ok(real
        .is_file()
        .then(|| std::fs::read(&real).unwrap_or_default()))
}

/// The sources one run reads, each once, and the tip of each checkout they are in.
#[derive(Default)]
pub(super) struct Sources {
    tips: HashMap<PathBuf, Option<String>>,
    texts: HashMap<String, Option<String>>,
}

impl Sources {
    /// The text of the source at `path` (its `~` replaced), None when no such source is here.
    pub(super) fn text(&mut self, path: &str) -> Result<Option<&str>, String> {
        if !self.texts.contains_key(path) {
            let t = text(path, &mut self.tips)?;
            let t = t.map(|t| String::from_utf8_lossy(&t).into_owned());
            self.texts.insert(path.to_string(), t);
        }
        Ok(self.texts[path].as_deref())
    }

    /// Whether each register row's anchor is still in its source (None: no such source here), its anchor
    /// matched as `grep -F` would, a line at a time. A `~` source is under `home`.
    pub(super) fn anchored(
        &mut self,
        register: &[Value],
        home: &str,
    ) -> Result<Vec<Option<bool>>, String> {
        let mut out = Vec::new();
        for row in register {
            let source = home_sub(&text_or_empty(row, "source")?, home);
            let anchor = anchor(row)?;
            let held = |t: &str| t.lines().any(|l| l.contains(&anchor));
            out.push(self.text(&source)?.map(held));
        }
        Ok(out)
    }
}

/// A row's anchor as it is matched against one line.
pub(super) fn anchor(row: &Value) -> Result<String, String> {
    Ok(text_or_empty(row, "anchor")?.replace('\n', " "))
}
