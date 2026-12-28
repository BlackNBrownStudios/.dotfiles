//! `project-map add --scaffold`: cut a new project's code from its type's template.
//!
//! Templates are data, in `.config/project-map/scaffold.json` (`PROJECT_MAP_SCAFFOLD` overrides):
//! `{ "<type>": { "git": <url>, "dest": <dir> } }` is cloned, its history dropped and a fresh
//! `git init` made; `{ "<type>": { "repo": <key>, "path": <rel>, "branch": <b>, "run": [<argv>] } }`
//! runs a generator in that registered repo and registers the path it made. `{name}` in path and
//! run is the project name. A type with no entry is refused.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use agent_core::forge::remote::git;
use project_map::Registry;

use super::add::Opts;
use crate::json::{self, Value};

/// What a template cuts and where.
pub(super) enum Template {
    /// Clone `url` into `dir`, history dropped.
    Git { url: String, dir: PathBuf },
    /// Run `argv` in the checkout `dir`, which makes `target`.
    Run {
        argv: Vec<String>,
        dir: PathBuf,
        target: PathBuf,
    },
}

/// What a scaffold cut, so a later failure or an interrupt removes exactly that: dropped, it
/// removes `created` (cleared once the project is registered) and names any change the generator
/// left in the checkout outside its folder, which is not ours to reset.
#[derive(Default)]
pub(super) struct Cut {
    pub(super) created: Option<PathBuf>,
    generator_in: Option<PathBuf>,
}

impl Drop for Cut {
    fn drop(&mut self) {
        if let Some(p) = self.created.take() {
            let _ = std::fs::remove_dir_all(&p).or_else(|_| std::fs::remove_file(&p));
        }
        if let Some(dir) = &self.generator_in {
            let d = dir.to_string_lossy();
            if git(&d, &["status", "--porcelain"]).is_some_and(|s| !s.is_empty()) {
                eprintln!(
                    "project-map: the generator left changes in {d}; review git -C {d} status"
                );
            }
        }
    }
}

/// The template file: `PROJECT_MAP_SCAFFOLD`, else this checkout's.
fn file() -> Result<PathBuf, String> {
    if let Some(f) = crate::env_set("PROJECT_MAP_SCAFFOLD") {
        return Ok(f.into());
    }
    let local = crate::front::local()?;
    let checkout = local.parent().unwrap_or(&local);
    Ok(checkout.join(".config/project-map/scaffold.json"))
}

/// Read the type's template and check where its output lands, touching nothing. Sets `o`'s
/// repo, path and branch (run) or repo_dir (git).
pub(super) fn plan(
    o: &mut Opts,
    in_paths: bool,
    m: &Value,
    reg: &Registry,
) -> Result<Template, String> {
    if in_paths {
        return Err(format!(
            "--scaffold cuts a new project; \"{}\" is already a key in paths",
            o.name
        ));
    }
    let f = file()?;
    let text = std::fs::read_to_string(&f)
        .map_err(|_| format!("--scaffold: no template file at {}", f.display()))?;
    let all = json::parse(&text)
        .ok_or_else(|| format!("--scaffold: {} is not valid JSON", f.display()))?;
    let tpl = match all.at(&o.ty) {
        t @ Value::Obj(_) => t,
        _ => {
            return Err(format!(
                "--scaffold: no template for type \"{}\" in {}",
                o.ty,
                f.display()
            ))
        }
    };
    if !tpl.str_at("git").is_empty() {
        return plan_git(o, tpl);
    }
    plan_run(o, tpl, m, reg)
}

fn plan_git(o: &mut Opts, tpl: &Value) -> Result<Template, String> {
    let ty = &o.ty;
    if !o.repo.is_empty() || !o.path.is_empty() {
        return Err(format!(
            "--scaffold: a {ty} template cuts a whole repo; --repo and --path do not apply"
        ));
    }
    let dir = if !o.repo_dir.is_empty() {
        o.repo_dir.clone()
    } else {
        let dest = tpl.str_at("dest");
        if dest.is_empty() {
            return Err(format!(
                "--scaffold: the {ty} template names no dest; give --repo-dir <new dir>"
            ));
        }
        let dest = match dest.strip_prefix('~') {
            Some(rest) => format!("{}{rest}", crate::var("HOME")),
            None => dest.to_string(),
        };
        format!("{dest}/{}", o.name)
    };
    if !dir.starts_with('/') {
        return Err(format!("--scaffold: {dir} must be an absolute path"));
    }
    let p = Path::new(&dir);
    if p.symlink_metadata().is_ok() {
        return Err(format!("--scaffold: {dir} already exists"));
    }
    let parent = p.parent().unwrap_or(Path::new("/"));
    if !parent.is_dir() {
        return Err(format!(
            "--scaffold: {} is not a directory",
            parent.display()
        ));
    }
    o.repo_dir = dir.clone();
    Ok(Template::Git {
        url: tpl.str_at("git").to_string(),
        dir: dir.into(),
    })
}

fn plan_run(o: &mut Opts, tpl: &Value, m: &Value, reg: &Registry) -> Result<Template, String> {
    let (ty, name) = (&o.ty, &o.name);
    let argv: Vec<String> = tpl.at("run").items().iter().map(Value::text).collect();
    if argv.is_empty() {
        return Err(format!(
            "--scaffold: the {ty} template has neither git nor run"
        ));
    }
    if !o.repo.is_empty() || !o.path.is_empty() || !o.repo_dir.is_empty() {
        return Err(format!("--scaffold: the {ty} template sets the repo and path; drop --repo, --path and --repo-dir"));
    }
    let (repo, path) = (
        tpl.str_at("repo"),
        tpl.str_at("path").replace("{name}", name),
    );
    if repo.is_empty() || path.is_empty() {
        return Err(format!("--scaffold: the {ty} template needs repo and path"));
    }
    let tbranch = tpl.str_at("branch").to_string();
    if !reg.known(repo) {
        return Err(format!(
            "--scaffold: template repo \"{repo}\" is not a registry key"
        ));
    }
    let dir = repo_path(m, repo);
    if !Path::new(&dir).join(".git").exists() || dir.is_empty() {
        let shown = if dir.is_empty() { "no path" } else { &dir };
        return Err(format!(
            "--scaffold: {repo} is not checked out on this machine ({shown})"
        ));
    }
    let target = Path::new(&dir).join(&path);
    if target.symlink_metadata().is_ok() {
        return Err(format!("--scaffold: {} already exists", target.display()));
    }
    // The generator writes into the checkout, so the output must land on the branch the registry
    // says and on no one's unfinished work.
    if !tbranch.is_empty() && git(&dir, &["branch", "--show-current"]).as_deref() != Some(&tbranch)
    {
        return Err(format!(
            "--scaffold: {dir} is not on {tbranch} (the template's branch)"
        ));
    }
    if git(&dir, &["status", "--porcelain"]).is_none_or(|s| !s.is_empty()) {
        return Err(format!(
            "--scaffold: {dir} has uncommitted changes; clean it first"
        ));
    }
    let argv = argv.iter().map(|a| a.replace("{name}", name)).collect();
    o.repo = repo.to_string();
    o.path = path;
    if o.branch.is_empty() {
        o.branch = tbranch;
    }
    Ok(Template::Run {
        argv,
        dir: dir.into(),
        target,
    })
}

/// The checkout path of repo key `repo` as the registry gives it: its tracker's `repo`, else the
/// key, looked up in `paths` in file order (project-name.sh's project_repo_path); empty for none.
pub(super) fn repo_path(m: &Value, repo: &str) -> String {
    let named = m.dig(&["trackers", repo]).str_at("repo");
    let name = if named.is_empty() { repo } else { named };
    m.at("paths")
        .entries()
        .iter()
        .find(|(_, v)| v.as_str() == Some(name))
        .map_or_else(String::new, |(k, _)| k.clone())
}

/// Cut the code; Err dies, and `cut` removes what was made. Sets `o.repo_dir` (git).
pub(super) fn cut(t: &Template, o: &mut Opts, m: &Value, cut: &mut Cut) -> Result<(), String> {
    match t {
        Template::Git { url, dir } => {
            cut.created = Some(dir.clone());
            let mut c = Command::new("git");
            c.args(["clone", "-q", "--depth", "1", "--"])
                .arg(url)
                .arg(dir);
            if !crate::status(&mut c).is_ok_and(|s| s.success()) {
                return Err(format!("--scaffold: could not clone {url}"));
            }
            let _ = std::fs::remove_dir_all(dir.join(".git"));
            if std::fs::read_dir(dir).map_or(true, |mut d| d.next().is_none()) {
                return Err(format!("--scaffold: {url} is an empty tree"));
            }
            if dir.join(".gitmodules").symlink_metadata().is_ok() {
                return Err(format!(
                    "--scaffold: {url} uses submodules, which a history-free cut cannot keep"
                ));
            }
            let d = dir.to_string_lossy();
            if git(&d, &["init", "-q", "-b", "main"]).is_none() {
                return Err(format!("--scaffold: git init failed in {d}"));
            }
            o.repo_dir = check_repo_dir(&d, m)?;
            println!(
                "scaffolded {}: {url} cut into {} (history dropped, nothing committed)",
                o.name, o.repo_dir
            );
        }
        Template::Run { argv, dir, target } => {
            cut.created = Some(target.clone());
            cut.generator_in = Some(dir.clone());
            let shown = argv.join(" ");
            let mut c = Command::new(&argv[0]);
            // PWD as a `cd` sets it, so a generator that reads it sees the registered path.
            c.args(&argv[1..]).current_dir(dir).env("PWD", dir);
            if !crate::status(&mut c).is_ok_and(|s| s.success()) {
                return Err(format!("--scaffold: {shown} failed in {}", dir.display()));
            }
            if !target.is_dir() {
                cut.created = None;
                return Err(format!(
                    "--scaffold: {shown} did not make {}",
                    target.display()
                ));
            }
            println!(
                "scaffolded {}: {shown} in {} made {} (nothing committed)",
                o.name,
                dir.display(),
                o.path
            );
        }
    }
    Ok(())
}

/// The checks a `--repo-dir` must pass; the resolved checkout root.
pub(super) fn check_repo_dir(dir: &str, m: &Value) -> Result<String, String> {
    if !Path::new(dir).is_dir() {
        return Err(format!("--repo-dir {dir} is not a directory"));
    }
    let real = std::fs::canonicalize(dir)
        .map_err(|e| format!("--repo-dir {dir}: {e}"))?
        .to_string_lossy()
        .into_owned();
    let top = git(&real, &["rev-parse", "--show-toplevel"])
        .ok_or_else(|| format!("--repo-dir {real} is not a git checkout"))?;
    let top_real = std::fs::canonicalize(&top)
        .map_or_else(|_| top.clone(), |p| p.to_string_lossy().into_owned());
    if top_real != real {
        return Err(format!(
            "--repo-dir {real} is inside {top}; give the checkout root"
        ));
    }
    if let Some(v) = m.at("paths").get(&real) {
        return Err(format!(
            "--repo-dir {real} is already registered as \"{}\"",
            v.text()
        ));
    }
    Ok(real)
}

/// A scaffold commits nothing, so the first commit is still ahead: print what the stage asks of
/// it. A new project has declared no stage, so it is checked at the first rung of the ladder. A
/// gap (exit 1) is the to-do list of a new project, not a failed add; a check that cannot run
/// (missing, or exit 2 and up) fails it. False when it failed.
pub(super) fn stage_check(name: &str) -> bool {
    let check = crate::var_or("STAGE_CHECK", "project-stage-check");
    if !crate::sandbox::on_path(&check) {
        eprintln!("project-map: {check} not found; {name} was not stage-checked (the entry stays)");
        return false;
    }
    let mut stages = Command::new("notes");
    stages.args(["projects", "--stages"]).stderr(Stdio::null());
    let out = crate::code_and_out(&mut stages).1;
    let mut c = Command::new(&check);
    c.arg(name);
    if let Some(first) = out.split_whitespace().next() {
        c.args(["--stage", first]);
    }
    let rc = crate::status(&mut c).map_or(127, crate::rc_of);
    match rc {
        0 => true,
        1 => {
            println!("project-map: {check} found a gap or an error for {name} (rows above); fix it before its first commit");
            true
        }
        _ => {
            eprintln!("project-map: {check} could not run for {name} (exit {rc}; the entry stays)");
            false
        }
    }
}
