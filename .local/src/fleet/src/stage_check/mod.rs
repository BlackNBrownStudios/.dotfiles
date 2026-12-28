//! `project-stage-check`: judge a project against the stages.md Requirements rows of its stage (or
//! the systems.md Criteria of its systems), print the gaps, and with `--file` keep them as rows on
//! its sheet. How a Check cell is written and run: `~/.local/src/docs/stages.md`, "Requirements";
//! the flags: `usage.txt`. The project's facts come from project-map (`project_map::Registry`), the
//! Check cells stay shell and run in `prelude.sh` (judge.rs).

mod docs;
mod file;
mod judge;
mod rows;
mod stage;
mod systems;
#[cfg(test)]
mod tests;

use crate::json::Value;
use project_map::Registry;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const HELP: &str = include_str!("usage.txt");

/// The priority reason (priority-reasons.tsv) of a rollup whose gate blocks: it holds the project at
/// its stage.
const STAGE_WHY: &str = "blocks-work";

/// The shallow mirror's ref an uncloned repo is read at.
const MIRROR_REF: &str = "refs/stage-check/tip";

/// An exit code: Err carries the code a failed step exits with, its reason already said.
type R<T> = Result<T, i32>;

/// Say `msg` as this tool's error and give exit 2.
fn die(msg: &str) -> i32 {
    eprintln!("project-stage-check: {msg}");
    2
}

fn usage(code: i32) -> i32 {
    print!("{HELP}");
    code
}

/// The flags, as the bash read them.
#[derive(Default)]
struct Args {
    name: String,
    target: String,
    systems: bool,
    only: String,
    json: bool,
    file: bool,
    list: bool,
    reqs: bool,
    by_dept: bool,
}

/// The flags, or the exit code of a usage error (said, with the usage printed).
fn parse(args: &[String]) -> R<Args> {
    let mut a = Args::default();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--stage" => a.target = it.next().ok_or_else(|| usage(2))?.clone(),
            "--systems" => a.systems = true,
            "--system" => {
                a.only = it.next().ok_or_else(|| usage(2))?.clone();
                a.systems = true;
            }
            "--json" => a.json = true,
            "--file" => a.file = true,
            "--list" => a.list = true,
            "--requirements" => a.reqs = true,
            "--by-dept" => a.by_dept = true,
            "-h" | "--help" => return Err(usage(0)),
            f if f.starts_with('-') => {
                eprintln!("project-stage-check: unknown flag {f}");
                return Err(usage(2));
            }
            n => {
                if !a.name.is_empty() {
                    return Err(usage(2));
                }
                a.name = n.to_string();
            }
        }
    }
    let bad = |msg: &str| {
        eprintln!("project-stage-check: {msg}");
        Err(usage(2))
    };
    if a.name.is_empty() && !a.reqs {
        return Err(usage(2));
    }
    if a.reqs && (!a.name.is_empty() || !a.target.is_empty() || a.systems || a.file || a.list) {
        return bad("--requirements takes no project, only --json");
    }
    if a.systems && !a.target.is_empty() {
        return bad("--stage and --systems do not mix");
    }
    if a.list && (a.file || !a.target.is_empty() || !a.only.is_empty()) {
        return bad("--list takes only --json");
    }
    if a.by_dept && (a.json || a.systems || !a.only.is_empty() || a.file || a.list || a.reqs) {
        return bad("--by-dept is a stage-mode view and takes only --stage");
    }
    Ok(a)
}

/// What a run knows of the project once its context is read.
pub(crate) struct Ctx {
    a: Args,
    stages_doc: String,
    systems_doc: String,
    /// The lab dir (`<root>/<name>` with a summary.md), empty when none.
    lab: String,
    /// Where `--file` writes: the project's own board and lab, or project-map's board for it.
    board: String,
    file_lab: String,
    typ: String,
    tags: Vec<String>,
    repo: String,
    root: String,
    doc_sub: String,
    doc_ref: String,
    mirror: bool,
    /// Where a predicate runs: ROOT, or an empty scratch dir.
    check_dir: String,
}

pub fn main(args: &[String]) -> i32 {
    match run(args) {
        Ok(c) | Err(c) => c,
    }
}

fn run(args: &[String]) -> R<i32> {
    let a = parse(args)?;
    let home = crate::var("HOME");
    let stages_doc = crate::var_or("STAGES_DOC", &format!("{home}/.local/src/docs/stages.md"));
    let systems_doc = crate::var_or("SYSTEMS_DOC", &format!("{home}/.local/src/docs/systems.md"));
    let doc = if a.systems || a.list {
        &systems_doc
    } else {
        &stages_doc
    };
    if std::fs::File::open(doc).is_err() {
        return Err(die(&format!("{doc} not found")));
    }
    if a.reqs {
        return docs::requirements(&stages_doc, a.json);
    }
    let mut c = context(a, stages_doc, systems_doc)?;
    if c.a.file {
        return file::file_gaps(&c);
    }
    let scratch = Scratch::new();
    c.check_dir = if !c.mirror && !c.root.is_empty() && Path::new(&c.root).is_dir() {
        c.root.clone()
    } else {
        scratch.path()
    };
    if c.a.list {
        return systems::list(&c);
    }
    if c.a.systems {
        return systems::systems(&c);
    }
    stage::stage(&mut c)
}

/// The empty dir a predicate runs from when the project has no folder here, made on first use and
/// removed when the run ends.
struct Scratch(std::cell::RefCell<Option<PathBuf>>);

impl Scratch {
    fn new() -> Self {
        Scratch(std::cell::RefCell::new(None))
    }

    fn path(&self) -> String {
        let mut slot = self.0.borrow_mut();
        let p = slot.get_or_insert_with(|| {
            let p = std::env::temp_dir().join(format!(
                "project-stage-check.{}.{}",
                std::process::id(),
                crate::clock::now_f64().to_bits()
            ));
            let _ = std::fs::create_dir_all(&p);
            p
        });
        p.to_string_lossy().into_owned()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Some(p) = self.0.get_mut() {
            let _ = std::fs::remove_dir(p);
        }
    }
}

/// The lab roots `lab_roots` prints (the private overlay's lab-roots.sh), None when it is not there.
fn lab_roots() -> Option<Vec<String>> {
    let lib = crate::var_or(
        "LAB_ROOTS_LIB",
        &format!("{}/.config/shared-hooks/lab-roots.sh", crate::var("HOME")),
    );
    std::fs::File::open(&lib).ok()?;
    let (rc, out) = crate::code_and_out(
        Command::new("bash")
            .args([
                "-c",
                ". \"$1\" || exit 3; declare -F lab_roots >/dev/null || exit 3; lab_roots",
                "_",
                &lib,
            ])
            .env_remove("BASH_ENV")
            .stdin(Stdio::null())
            .stderr(Stdio::inherit()),
    );
    (rc != 3).then(|| out.lines().map(str::to_string).collect())
}

/// The first root holding `<root>/<name>/summary.md`, as `<root>/<name>`.
fn lab_of(roots: &[String], name: &str) -> String {
    roots
        .iter()
        .map(|r| format!("{r}/{name}"))
        .find(|d| Path::new(&format!("{d}/summary.md")).is_file())
        .unwrap_or_default()
}

fn context(a: Args, stages_doc: String, systems_doc: String) -> R<Ctx> {
    let name = a.name.clone();
    let map = project_map::map_path();
    let reg = Registry::from_path(&map);
    let roots = lab_roots();
    let lab = roots
        .as_deref()
        .map(|r| lab_of(r, &name))
        .unwrap_or_default();
    let (board, file_lab) = match (lab.is_empty() && a.systems, &roots, &reg) {
        (true, Some(roots), Some(reg)) => board_lab(reg, roots, &name),
        _ => (name.clone(), lab.clone()),
    };
    let field = |n: &str, k: &str| reg.as_ref().map(|r| r.field(n, k)).unwrap_or_default();
    let typ = reg
        .as_ref()
        .map(|r| r.inherited(&name, "type"))
        .unwrap_or_default();
    let tags = tags_of(&map, reg.as_ref(), &name, &typ)?;
    if lab.is_empty() && typ.is_empty() {
        return Err(die(&format!(
            "no lab dir and no project-map type for \"{name}\""
        )));
    }
    let (repo, mirror) = repo_of(&a, reg.as_ref())?;
    let sub = field(&name, "path");
    let root = match (repo.is_empty(), sub.is_empty()) {
        (true, _) => String::new(),
        (false, true) => repo.clone(),
        (false, false) => format!("{repo}/{sub}"),
    };
    let doc_sub = doc_sub_of(&sub, &field(&name, "docs"));
    let doc_ref = doc_ref(&a, &repo, mirror)?;
    Ok(Ctx {
        a,
        stages_doc,
        systems_doc,
        lab,
        board,
        file_lab,
        typ,
        tags,
        repo,
        root,
        doc_sub,
        doc_ref,
        mirror,
        check_dir: String::new(),
    })
}

/// The board and lab a lab-less project's systems rows go on: its project-map `board`'s, when
/// that board has a lab; else its own name and no lab.
fn board_lab(reg: &Registry, roots: &[String], name: &str) -> (String, String) {
    if let Some(b) = reg.board(name).filter(|b| !b.is_empty() && *b != name) {
        let l = lab_of(roots, &b);
        if !l.is_empty() {
            return (b, l);
        }
    }
    (name.to_string(), String::new())
}

/// The Applies tags the project takes: `base`, its type (`none` without one), and `store` when it
/// ships through a store.
fn tags_of(map: &Path, reg: Option<&Registry>, name: &str, typ: &str) -> R<Vec<String>> {
    let mut tags = vec![
        "base".to_string(),
        if typ.is_empty() { "none" } else { typ }.to_string(),
    ];
    let store = typ == "game" || {
        let lab_names = reg.map(|r| r.lab_names(name)).unwrap_or_default();
        ships_through_store(map, name, &lab_names).ok_or_else(|| {
            die(&format!(
                "cannot read the targets of \"{name}\" from {}",
                map.display()
            ))
        })?
    };
    if store {
        tags.push("store".into());
    }
    Ok(tags)
}

/// The project's checkout, `~` expanded, and whether it is the shallow mirror: a repo not cloned
/// here is read from a mirror, save for `--list` and `--file`, which read no repo.
fn repo_of(a: &Args, reg: Option<&Registry>) -> R<(String, bool)> {
    let mut repo = reg
        .and_then(|r| r.repo_path(&a.name).map(str::to_string))
        .unwrap_or_default();
    if let Some(rest) = repo.strip_prefix('~') {
        repo = format!("{}{rest}", crate::var("HOME"));
    }
    if a.list || a.file || repo.is_empty() || Path::new(&repo).is_dir() {
        return Ok((repo, false));
    }
    Ok((mirror_repo(reg.ok_or(2)?, &a.name, &repo)?, true))
}

/// DOC_SUB: the project's `docs` dir (`./` and a trailing `/` dropped, `.` for none), else its `path`.
fn doc_sub_of(sub: &str, docs: &str) -> String {
    if docs.is_empty() {
        return sub.to_string();
    }
    let d = docs.strip_prefix("./").unwrap_or(docs);
    let d = d.strip_suffix('/').unwrap_or(d);
    if d == "." { "" } else { d }.to_string()
}

/// Whether a project with no game type ships through a store: a steam, play or testflight target
/// (release-state's store probes) in project-map `targets`, its own entry's, else its lab siblings'.
/// None when the map cannot be read or a target is not the shape jq reads.
fn ships_through_store(map: &Path, name: &str, lab_names: &[String]) -> Option<bool> {
    let raw = crate::json::parse(&std::fs::read_to_string(map).ok()?)?;
    let trackers = raw.get("trackers");
    let st = |n: &str| match trackers.and_then(|t| t.get(n)) {
        Some(t @ Value::Obj(_)) => match t.get("targets") {
            Some(Value::Arr(a)) => Some(a.clone()),
            _ => None,
        },
        _ => None,
    };
    let targets: Vec<Value> = match st(name) {
        Some(own) => own,
        None => lab_names.iter().filter_map(|n| st(n)).flatten().collect(),
    };
    let mut keys = Vec::new();
    for t in &targets {
        let live = match t {
            Value::Obj(_) => t.get("live").cloned().unwrap_or_default(),
            Value::Null => Value::Null,
            _ => return None,
        };
        match live {
            Value::Null | Value::Bool(false) => {}
            Value::Obj(kv) => keys.extend(kv.into_iter().map(|(k, _)| k)),
            Value::Arr(_) => {}
            _ => return None,
        }
    }
    Some(
        keys.iter()
            .any(|k| matches!(k.as_str(), "steam" | "play" | "testflight")),
    )
}

/// The shallow bare mirror of an uncloned repo, fetched now: the repo key's `forgejo` slug on
/// project-map's `forges.forgejo` host, else its `github` slug on github.com, at its `branch` (else
/// the remote's HEAD), one per repo key under STAGE_CHECK_MIRRORS. The fetch runs over this host's
/// credentials (origin-repo.sh host_creds) with LFS smudge off, under a lock per mirror, so
/// overlapping runs wait their turn instead of failing on git's ref or shallow lock. A failed fetch
/// exits 2: a stale mirror is never judged as today's tree.
fn mirror_repo(reg: &Registry, name: &str, checkout: &str) -> R<String> {
    let key = reg.repo_name(name);
    let host = reg.forge_host("forgejo").unwrap_or("");
    let (fj, gh) = (reg.field(key, "forgejo"), reg.field(key, "github"));
    let url = if reg.tracker(key).is_none() {
        String::new()
    } else if !fj.is_empty() && !host.is_empty() {
        format!("https://{host}/{fj}.git")
    } else if !gh.is_empty() {
        format!("https://github.com/{gh}.git")
    } else {
        String::new()
    };
    if url.is_empty() {
        return Err(die(&format!("{checkout} is not checked out here, and project-map gives \"{key}\" no forgejo or github slug to fetch it from")));
    }
    let branch = reg.field(key, "branch");
    let base = crate::env_set("STAGE_CHECK_MIRRORS").unwrap_or_else(|| {
        let cache = crate::var_or("XDG_CACHE_HOME", &format!("{}/.cache", crate::var("HOME")));
        format!("{cache}/project-stage-check")
    });
    let leaf = Path::new(checkout)
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    let m = format!("{base}/{key}/{leaf}");
    if std::fs::create_dir_all(&m).is_err() {
        return Err(2);
    }
    let lib = crate::front::local()
        .map(|l| l.join("lib/origin-repo.sh").to_string_lossy().into_owned())
        .unwrap_or_default();
    let refspec = format!(
        "+{}:{MIRROR_REF}",
        if branch.is_empty() { "HEAD" } else { &branch }
    );
    // mechanism: a hang guard on the lock wait and on one fetch; measured: a whole run, its fetch
    // included, took 1 to 10 s for each of the five uncloned repos, cold and warm (2026-12-18).
    let script = r#". "$1" || exit 1
m="$2"
( flock -w 120 9 || exit 1
  [ -f "$m/HEAD" ] || git init -q --bare "$m" || exit 1
  GIT_LFS_SKIP_SMUDGE=1 host_creds timeout 120 git -C "$m" fetch -q --depth 1 --no-tags "$3" "$4"
) 9>"$m.lock" >&2"#;
    let ok = crate::status(
        Command::new("bash")
            .args(["-c", script, "_", &lib, &m, &url, &refspec])
            .env_remove("BASH_ENV")
            .stdin(Stdio::null()),
    )
    .is_ok_and(|s| s.success());
    if !ok {
        return Err(die(&format!(
            "{checkout} is not checked out here, and the fetch of {url} into {m} failed"
        )));
    }
    Ok(m)
}

/// `git -C <dir> <args>`'s stdout, trimmed, when it succeeds.
fn git(dir: &str, args: &[&str]) -> Option<String> {
    let (rc, out) = crate::code_and_out(
        Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    );
    (rc == 0).then(|| out.trim_end_matches('\n').to_string())
}

/// DOC_REF: the tree the doc helpers read. A mirror's tip; else the default branch of the remote the
/// checkout lands on (agent_core's forge_remote, the rule agent-land shares: home-config's is
/// `forgejo`, else origin) as last fetched, since a clone can be weeks behind it. A repo without that
/// remote has no other copy, so it reads its working tree (empty).
fn doc_ref(a: &Args, repo: &str, mirror: bool) -> R<String> {
    if mirror {
        return git(repo, &["rev-parse", "--verify", "-q", MIRROR_REF])
            .ok_or_else(|| die(&format!("the mirror {repo} has no {MIRROR_REF}")));
    }
    if a.list || repo.is_empty() || !Path::new(repo).is_dir() {
        return Ok(String::new());
    }
    use agent_core::forge::remote::{forge_remote, state_dir, Hosts, NotForgejo};
    let hosts = Hosts::from_env();
    let remote = match forge_remote(repo, &hosts, &state_dir()) {
        Ok((r, _)) => r,
        Err(NotForgejo::Unlisted) => {
            eprintln!("project-stage-check: {repo} lands on Forgejo, but none of its remotes is on a host SO_FORGEJO_HOSTS lists ({}), so docs are read from origin, which can lag it", hosts.0);
            "origin".into()
        }
        Err(NotForgejo::GitHub) => "origin".into(),
    };
    if git(repo, &["remote", "get-url", &remote]).is_none() {
        return Ok(String::new());
    }
    let branch = crate::var("MERGE_PROOF_BRANCH");
    let got = agent_core::merge_proof::merge_proof_ref(repo, &remote, &branch).and_then(|r| {
        git(
            repo,
            &["rev-parse", "--verify", "-q", &format!("refs/remotes/{r}")],
        )
    });
    Ok(got.unwrap_or_else(|| {
        eprintln!("project-stage-check: {repo}: its {remote} remote has no default branch fetched (merge_proof_ref), so docs are read from its working tree (git -C {repo} fetch {remote})");
        String::new()
    }))
}

impl Ctx {
    /// The Applies cell names one of TAGS.
    fn applies(&self, cell: &str) -> bool {
        cell.replace(',', " ")
            .split_whitespace()
            .any(|t| self.tags.iter().any(|g| g == t))
    }

    fn tags_text(&self) -> String {
        self.tags.join(" ")
    }
}

/// The `*.md` files of `dir`, hidden ones skipped, sorted as a shell glob lists them.
fn md_files(dir: &str) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let n = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            !n.starts_with('.') && n.ends_with(".md") && p.is_file()
        })
        .collect();
    files.sort();
    files
}

/// The stage ladder: LAB_STAGES, else `notes projects --stages` (lab-feed.sh `lab_stages`).
fn ladder_text() -> String {
    crate::env_set("LAB_STAGES").unwrap_or_else(notes_stages)
}

/// `notes projects --stages`, its stderr dropped.
fn notes_stages() -> String {
    let (_, out) = crate::code_and_out(
        Command::new("notes")
            .args(["projects", "--stages"])
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    );
    out.trim_end_matches('\n').to_string()
}

/// `lab_stage_at_least <stage> <floor>`: both on the ladder, the stage at the floor or above.
fn at_least(ladder: &[&str], stage: &str, floor: &str) -> bool {
    let at = |s: &str| ladder.iter().position(|l| *l == s);
    !stage.is_empty() && matches!((at(stage), at(floor)), (Some(s), Some(f)) if s >= f)
}

/// lab-feed.sh `lab_front_page`: the lab's front page as notes names it; said and exit 2 when none.
fn front_page(lab: &str) -> R<String> {
    let dir = lab.strip_suffix('/').unwrap_or(lab);
    let (rc, out) = crate::code_and_out(
        Command::new("notes")
            .args(["projects", "--front-page", dir])
            .stdin(Stdio::null())
            .stderr(Stdio::inherit()),
    );
    let page = out.trim_end_matches('\n');
    if rc != 0 || page.is_empty() {
        eprintln!("lab_front_page: notes projects --front-page printed no path for {lab}");
        return Err(2);
    }
    Ok(page.to_string())
}

/// lab-feed.sh `lab_head_tag`: the first tag of the ladder in the page's head (above its first `## `).
fn head_tag<'a>(page: &str, ladder: &[&'a str]) -> Option<&'a str> {
    let text = std::fs::read(page).ok()?;
    crate::text::head_tag(&String::from_utf8_lossy(&text), ladder)
}

/// `notes <args>`: stdin closed, stderr through; the exit code (127 when it cannot start) and stdout.
fn notes_out(args: &[&str]) -> (i32, String) {
    crate::code_and_out(
        Command::new("notes")
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::inherit()),
    )
}

/// `notes <args> >/dev/null`: the exit code, 127 when it cannot start.
fn notes_quiet(args: &[&str]) -> i32 {
    crate::status(
        Command::new("notes")
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null()),
    )
    .map(crate::rc_of)
    .unwrap_or(127)
}
