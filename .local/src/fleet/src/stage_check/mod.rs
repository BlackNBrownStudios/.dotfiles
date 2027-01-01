//! `project-stage-check`: judge a project against the stages.md Requirements rows of its stage (or
//! the systems.md Criteria of its systems), print the gaps, and with `--file` keep them as rows on
//! its sheet. How a Check cell is written and run: `~/.local/src/docs/stages.md`, "Requirements";
//! the flags: `usage.txt`. The project's facts come from project-map (`project_map::Registry`), the
//! Check cells stay shell, run by judge.rs over this binary's `--helper` verbs (helpers.rs).

mod docs;
mod file;
mod helpers;
mod judge;
mod mirror;
mod rows;
mod stage;
mod systems;
#[cfg(test)]
mod tests;

pub use helpers::context_budget;
pub(crate) use systems::builds as systems_build;

use agent_core::forge::remote::git;
use fleet_base::json::Value;
use project_map::Registry;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The priority reason (priority-reasons.tsv) of a rollup whose gate blocks: it holds the project at
/// its stage.
const STAGE_WHY: &str = "blocks-work";

/// The shallow mirror's ref an uncloned repo is read at.
const MIRROR_REF: &str = "refs/stage-check/tip";

/// An exit code: Err carries the code a failed step exits with, its reason already said.
type R<T> = Result<T, i32>;

/// The title project-stage-check files `target`'s rollup row under, the one `rollup` knows it by.
pub(crate) fn rollup_title(target: &str) -> String {
    format!("chore(stage): meet the {target} stage standard")
}

/// Say `msg` as this tool's error and give exit 2.
fn die(msg: &str) -> i32 {
    crate::die("project-stage-check", msg)
}

fn usage(code: i32) -> i32 {
    print!("{}", include_str!("usage.txt"));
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
    if let Some(("--helper", rest)) = args.split_first().map(|(f, r)| (f.as_str(), r)) {
        return Ok(helpers::run(rest));
    }
    let a = parse(args)?;
    let home = fleet_base::var("HOME");
    let stages_doc = crate::var_or("STAGES_DOC", &format!("{home}/.local/src/docs/stages.md"));
    let systems_doc = systems_doc();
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

/// The systems doc: SYSTEMS_DOC, else the deployed one.
pub(crate) fn systems_doc() -> String {
    let home = fleet_base::var("HOME");
    crate::var_or("SYSTEMS_DOC", &format!("{home}/.local/src/docs/systems.md"))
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
                fleet_base::clock::now_f64().to_bits()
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

/// The lab roots, as lab-roots.sh `lab_roots` lists them: LAB_CURRENT alone when set, else the
/// `notes path projects` of each notes profile this machine owns that is a directory here. A box
/// pinned by `[hostname_map]` owns its one profile, any other every profile. None when `notes`
/// cannot be run. A second copy of lab-roots.sh until notes owns one roots op (the outbox row from this item).
pub(crate) fn lab_roots() -> Option<Vec<String>> {
    if let Some(c) = crate::env_set("LAB_CURRENT") {
        return Some(vec![c]);
    }
    let notes = |args: &[&str]| {
        fleet_base::code_and_out(
            Command::new("notes")
                .args(args)
                .stdin(Stdio::null())
                .stderr(Stdio::null()),
        )
    };
    let (rc, cfg) = notes(&["config"]);
    if rc == 127 {
        return None;
    }
    let profiles: Vec<String> = if rc != 0 {
        Vec::new()
    } else if cfg
        .lines()
        .any(|l| l.starts_with("resolved by hostname_map["))
    {
        cfg.lines()
            .map(|l| l.split_whitespace().collect::<Vec<_>>())
            .find(|w| w.first() == Some(&"profile"))
            .and_then(|w| w.get(1).map(|p| p.to_string()))
            .into_iter()
            .collect()
    } else {
        let (_, out) = notes(&["config", "--profiles"]);
        out.lines().map(str::to_string).collect()
    };
    let root = |p: &String| {
        let (rc, out) = notes(&["--profile", p, "path", "projects"]);
        let r = out.trim_end_matches('\n');
        (rc == 0 && !r.is_empty() && Path::new(r).is_dir()).then(|| r.to_string())
    };
    Some(
        profiles
            .iter()
            .filter(|p| !p.is_empty())
            .filter_map(root)
            .collect(),
    )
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
    let tags =
        tags_of(systems::map_json().as_ref(), reg.as_ref(), &name, &typ).ok_or_else(|| {
            die(&format!(
                "cannot read the targets of \"{name}\" from {}",
                map.display()
            ))
        })?;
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
/// ships through a store. None when its targets cannot be read from the map.
fn tags_of(
    map: Option<&Value>,
    reg: Option<&Registry>,
    name: &str,
    typ: &str,
) -> Option<Vec<String>> {
    let mut tags = vec![
        "base".to_string(),
        if typ.is_empty() { "none" } else { typ }.to_string(),
    ];
    let store = typ == "game" || {
        let lab_names = reg.map(|r| r.lab_names(name)).unwrap_or_default();
        ships_through_store(map?, name, &lab_names)?
    };
    if store {
        tags.push("store".into());
    }
    Some(tags)
}

/// The project's checkout, `~` expanded, and whether it is the shallow mirror: a repo not cloned
/// here is read from a mirror, save for `--list` and `--file`, which read no repo.
fn repo_of(a: &Args, reg: Option<&Registry>) -> R<(String, bool)> {
    let mut repo = reg
        .and_then(|r| r.repo_path(&a.name).map(str::to_string))
        .unwrap_or_default();
    if let Some(rest) = repo.strip_prefix('~') {
        repo = format!("{}{rest}", fleet_base::var("HOME"));
    }
    if a.list || a.file || repo.is_empty() || Path::new(&repo).is_dir() {
        return Ok((repo, false));
    }
    Ok((
        mirror::mirror_repo(
            reg.ok_or_else(|| die("project-map unreadable"))?,
            &a.name,
            &repo,
        )?,
        true,
    ))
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
/// None when a target is not the shape jq reads.
fn ships_through_store(map: &Value, name: &str, lab_names: &[String]) -> Option<bool> {
    let trackers = map.get("trackers");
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
    let branch = fleet_base::var("MERGE_PROOF_BRANCH");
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
pub(crate) fn ladder_text() -> String {
    crate::env_set("LAB_STAGES").unwrap_or_else(notes_stages)
}

/// `notes projects --stages`, its stderr dropped.
fn notes_stages() -> String {
    let (_, out) = fleet_base::code_and_out(
        Command::new("notes")
            .args(["projects", "--stages"])
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    );
    out.trim_end_matches('\n').to_string()
}

/// Both on the ladder, the stage at the floor or above.
fn at_least(ladder: &[&str], stage: &str, floor: &str) -> bool {
    let at = |s: &str| ladder.iter().position(|l| *l == s);
    !stage.is_empty() && matches!((at(stage), at(floor)), (Some(s), Some(f)) if s >= f)
}

/// lab-feed.sh `lab_front_page`: the lab's front page as notes names it; said and exit 2 when none.
pub(crate) fn front_page(lab: &str) -> R<String> {
    let dir = lab.strip_suffix('/').unwrap_or(lab);
    let (rc, out) = fleet_base::code_and_out(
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
    fleet_base::code_and_out(
        Command::new("notes")
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::inherit()),
    )
}

/// `notes <args> >/dev/null`: the exit code, 127 when it cannot start.
fn notes_quiet(args: &[&str]) -> i32 {
    fleet_base::status(
        Command::new("notes")
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null()),
    )
    .map(crate::rc_of)
    .unwrap_or(127)
}
