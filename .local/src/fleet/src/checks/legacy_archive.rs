//! release-legacy-archive - the ledger of a project's legacy releases, and their run logs on the NAS.
//!
//!   release-legacy-archive [--dry-run] [--no-logs] <project>
//!
//! Covers <project> and the projects whose registry `repo` is it; a project in a repo whose own
//! project has no lab (an app in a monorepo) is covered alone. Writes, whole, the lab project's
//! versions/legacy.md (legacy tags, release runs, Deployments) and copies each legacy run's log zip
//! to $RELEASE_ARCHIVE_DIR/<project>/<run-id>.zip once. Legacy is release-state's provenance, read
//! through `release-state provenance` (`$RELEASE_STATE`, default the sibling `.local/bin/release-state`),
//! never recomputed. Deletes nothing. --dry-run prints the ledger and writes nothing; --no-logs
//! copies no zip. Exit 1 when a log failed for a reason other than expiry or a Deployment status was
//! not read, so a rerun picks it up; 2 for a refusal.
//! Rules: docs/operations/release-state.md, Legacy archive.

use crate::clock;
use crate::json::{self, Value};
use crate::release_state::scope;
use agent_core::forge::remote;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::process::{Command, Stdio};

const TOOL: &str = "release-legacy-archive";
const USAGE: &str = "  release-legacy-archive [--dry-run] [--no-logs] <project>";
const ARCHIVE_DIR: &str = "/mnt/nas/private/releases/legacy";
// Timeout guards, in seconds: one API page or status, and one log zip download.
const API_TIMEOUT: &str = "30"; // mechanism: one GitHub API page answers in seconds; past this it hangs
const LOG_TIMEOUT: &str = "300"; // mechanism: one run's log zip, tens of MB over the API
const GH_PAGE: u32 = 100; // mechanism: the Actions and Deployments APIs' largest page

/// The arguments: `--dry-run`, `--no-logs` and the project.
#[derive(Debug, PartialEq)]
struct Opts {
    dry: bool,
    logs: bool,
    proj: String,
}

pub fn cli(args: &[String]) -> i32 {
    let o = match parse_args(args) {
        Ok(o) => o,
        Err(code) => {
            println!("{USAGE}");
            return code;
        }
    };
    match run(&o) {
        Ok(code) => code,
        Err(msg) => {
            eprintln!("{TOOL}: {msg}");
            2
        }
    }
}

/// Err is the usage exit: 0 for `-h`, 2 for a bad argument or a missing project.
fn parse_args(args: &[String]) -> Result<Opts, i32> {
    let mut o = Opts {
        dry: false,
        logs: true,
        proj: String::new(),
    };
    for a in args {
        match a.as_str() {
            "--dry-run" => o.dry = true,
            "--no-logs" => o.logs = false,
            "-h" | "--help" => return Err(0),
            f if f.starts_with('-') => return Err(2),
            _ if !o.proj.is_empty() => return Err(2),
            p => o.proj = p.to_string(),
        }
    }
    if o.proj.is_empty() {
        return Err(2);
    }
    Ok(o)
}

/// The checkout and GitHub facts one run reads and writes against.
struct Site {
    repo: String,
    repo_key: String,
    slug: String,
    root: String,
}

/// Resolve the project's checkout, GitHub slug and lab root, or say why it cannot be done.
fn locate(proj: &str, reg: &project_map::Registry) -> Result<Site, String> {
    let repo_key = scope::repo_name(reg, proj);
    if repo_key != proj && !scope::field(reg, &repo_key, "lab").is_empty() {
        return Err(format!(
            "{proj} shares {repo_key}'s checkout; run it for {repo_key}, which covers {proj}"
        ));
    }
    let repo = scope::repo_path(reg, proj);
    if repo.is_empty() || !Path::new(&repo).join(".git").is_dir() {
        return Err(format!("{proj} has no checkout"));
    }
    let slug = github_slug(&repo);
    if slug.is_empty() {
        return Err(format!(
            "{proj}'s checkout has no GitHub origin, so no runs or Deployments to read"
        ));
    }
    let lab = scope::field(reg, proj, "lab");
    if lab.is_empty() {
        return Err(format!(
            "{proj} has no lab, so no versions/ to write the ledger in"
        ));
    }
    let root = lab_root(&lab);
    if root.is_empty() || !Path::new(&root).join(proj).is_dir() {
        let under = if root.is_empty() {
            format!("the {lab} profile")
        } else {
            root.clone()
        };
        return Err(format!("no lab project dir for {proj} under {under}"));
    }
    Ok(Site {
        repo,
        repo_key,
        slug,
        root,
    })
}

/// The projects covered: <project> and the ones that name it as their repo, or <project> alone
/// in a repo with no ledger of its own.
fn covered_projects(reg: &project_map::Registry, proj: &str, repo_key: &str) -> Vec<String> {
    let mut projects: Vec<String> = if repo_key == proj {
        reg.lab_names(proj)
            .into_iter()
            .filter(|p| reg.tracker(p).is_some())
            .collect()
    } else {
        Vec::new()
    };
    if projects.is_empty() {
        projects.push(proj.to_string());
    }
    projects
}

/// Every tag each project owns, with its provenance, tagged with the project. The first call
/// fetches the remote's tags; its stderr names a fetch that failed.
fn collect_tags(rs: &str, projects: &[String]) -> Result<Vec<Value>, String> {
    let mut tags: Vec<Value> = Vec::new();
    for (i, p) in projects.iter().enumerate() {
        let mut args = vec!["provenance".to_string()];
        if i == 0 {
            args.push("--fetch".into());
        }
        args.push(p.clone());
        let rows = provenance(rs, &args, Stdio::inherit())
            .ok_or_else(|| format!("release-state provenance {p} failed"))?;
        tags.extend(rows.into_iter().map(|mut r| {
            r.put("project", json::text(p));
            r
        }));
    }
    Ok(tags)
}

/// The release runs that are legacy, newest first. A run's tag is its head branch when that is a
/// tag one of the projects owns; a tag owned by none of them is another product's, and the run is
/// left out.
fn legacy_runs_of(
    site: &Site,
    raw: &Value,
    projects: &[String],
    tagmap: &HashMap<String, Value>,
    start: Option<f64>,
) -> Result<Vec<Value>, String> {
    let (repo, slug) = (&site.repo, &site.slug);
    let mut runs: Vec<Value> = Vec::new();
    for wf in &workflows(raw, &site.repo_key, projects) {
        let filter = format!(
            ".workflow_runs[] | {{id, workflow: \"{wf}\", branch: .head_branch, event, status, conclusion, created_at, url: .html_url}}"
        );
        let page = gh_pages(
            &format!("repos/{slug}/actions/workflows/{wf}/runs?per_page={GH_PAGE}"),
            &filter,
        )
        .ok_or_else(|| format!("could not list the runs of {wf} in {slug}"))?;
        runs.extend(page);
    }
    let is_tag = |b: &str| {
        let mut c = Command::new("git");
        c.args(["-C", repo.as_str(), "rev-parse", "-q", "--verify"])
            .arg(format!("refs/tags/{b}"))
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        crate::status(&mut c).is_ok_and(|s| s.success())
    };
    Ok(newest_first(
        runs.iter()
            .filter_map(|r| classify(r, tagmap, start, &is_tag))
            .filter(|r| r.at("provenance").as_str() == Some("legacy"))
            .collect(),
    ))
}

/// Each (version, recorded) pair's provenance per owning project, keyed `project\tvalue\tat`.
/// release-state places a version with no x.y.z by its date.
fn provenance_map(
    rs: &str,
    deploys: &[Value],
    epochs: &[i64],
) -> Result<HashMap<String, Value>, String> {
    let owners_seen: BTreeSet<String> = deploys.iter().map(|d| d.at("project").text()).collect();
    let mut pm: HashMap<String, Value> = HashMap::new();
    for p in &owners_seen {
        let mut args = vec!["provenance".to_string(), "--dated".into(), p.clone()];
        args.extend(dated_pairs(deploys, epochs, p));
        let rows = provenance(rs, &args, Stdio::null())
            .ok_or_else(|| format!("release-state provenance {p} failed"))?;
        for r in rows {
            let key = format!("{p}\t{}\t{}", r.at("value").text(), r.at("at").text());
            pm.insert(key, r.at("provenance").clone());
        }
    }
    Ok(pm)
}

/// Deployments: each one's version (its description, else its ref) held to the provenance of
/// the project whose target it records; a job environment no target names (`steam`, `cut`)
/// goes to the project owning the version's tag, else the repo's own project. Keeps the legacy
/// ones, newest first, each with its newest status (one call each).
fn legacy_deploys_of(
    site: &Site,
    raw: &Value,
    rs: &str,
    projects: &[String],
    tagmap: &HashMap<String, Value>,
) -> Result<Vec<Value>, String> {
    let slug = &site.slug;
    let deploys_raw = gh_pages(
        &format!("repos/{slug}/deployments?per_page={GH_PAGE}"),
        DEPLOY_JQ,
    )
    .ok_or_else(|| format!("could not list the Deployments of {slug}"))?;
    let own = owners(raw);
    let deploys: Vec<Value> = deploys_raw
        .into_iter()
        .map(|d| deploy_row(d, &own, tagmap, &site.repo_key))
        .collect();
    let hold_err = || format!("could not hold the Deployments of {slug} to their provenance");
    let epochs: Vec<i64> = deploys
        .iter()
        .map(|d| fromdate(d.at("created_at")))
        .collect::<Option<_>>()
        .ok_or_else(hold_err)?;
    let pm = provenance_map(rs, &deploys, &epochs)?;
    let legacy = newest_first(
        deploys
            .into_iter()
            .zip(&epochs)
            .filter_map(|(mut d, at)| {
                let key = deploy_key(&d, *at);
                let pv = pm.get(&key).filter(|v| v.truthy()).cloned();
                let pv = pv.unwrap_or_else(|| json::text("legacy"));
                d.put("provenance", pv);
                let mine = projects.iter().any(|p| d.at("project").as_str() == Some(p));
                (d.at("provenance").as_str() == Some("legacy") && mine).then_some(d)
            })
            .collect(),
    );
    Ok(legacy
        .into_iter()
        .map(|mut d| {
            let st = deploy_state(slug, &d.at("id").text());
            d.put("state", Value::Str(st));
            d
        })
        .collect())
}

/// Copy each legacy run's log zip once. A 404 or 410 is a log GitHub no longer keeps.
fn copy_logs(
    o: &Opts,
    slug: &str,
    dest: &str,
    runs: &[Value],
) -> Result<(Vec<(String, String)>, Counts), String> {
    if o.logs && !o.dry && (std::fs::create_dir_all(dest).is_err() || !writable(dest)) {
        return Err(format!("cannot write {dest}"));
    }
    let mut n = Counts::default();
    let mut logs: Vec<(String, String)> = Vec::new();
    for r in runs {
        let id = r.at("id").text();
        let word = log_copy(o, slug, dest, &id, &r.at("status").text(), &mut n);
        logs.push((id, word.into()));
    }
    Ok((logs, n))
}

/// Print the ledger on a dry run, else write it to `ledger_path`.
fn emit_ledger(dry: bool, ledger_path: &str, text: &str) -> Result<(), String> {
    if dry {
        print!("{text}");
        return Ok(());
    }
    let wrote = Path::new(ledger_path)
        .parent()
        .is_some_and(|d| std::fs::create_dir_all(d).is_ok())
        && std::fs::write(ledger_path, text).is_ok();
    if !wrote {
        return Err(format!("cannot write {ledger_path}"));
    }
    println!("wrote {ledger_path}");
    Ok(())
}

/// Where each covered project's release line starts, for the ledger header.
fn line_starts(reg: &project_map::Registry, projects: &[String]) -> String {
    projects
        .iter()
        .map(|p| match scope::field(reg, p, "releaseFrom") {
            f if f.is_empty() => format!("{p} has no line yet"),
            f => format!("{p} starts its line at {f}"),
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn run(o: &Opts) -> Result<i32, String> {
    let proj = o.proj.as_str();
    let map = project_map::map_path();
    if !map.is_file() {
        return Err("no project map".into());
    }
    let raw = std::fs::read_to_string(&map)
        .ok()
        .and_then(|t| json::parse(&t))
        .unwrap_or(Value::Null);
    let reg = scope::registry();
    let site = locate(proj, &reg)?;
    let root = &site.root;
    let ledger_path = format!("{root}/{proj}/versions/legacy.md");
    let rs = release_state()?;
    let projects = covered_projects(&reg, proj, &site.repo_key);
    let tags = collect_tags(&rs, &projects)?;
    let tagmap = tag_map(&tags);

    // Where the line starts: the oldest flow tag of <project>. A run with no tag before it is
    // legacy; with no flow tag yet, every run is.
    let start = line_start(&tags, proj);
    let legacy_runs = legacy_runs_of(&site, &raw, &projects, &tagmap, start)?;
    let legacy_deploys = legacy_deploys_of(&site, &raw, &rs, &projects, &tagmap)?;
    let unread = legacy_deploys
        .iter()
        .filter(|d| d.at("state").as_str() == Some("not read"))
        .count();

    let dest = format!(
        "{}/{proj}",
        crate::var_or("RELEASE_ARCHIVE_DIR", ARCHIVE_DIR)
    );
    let (logs, n) = copy_logs(o, &site.slug, &dest, &legacy_runs)?;

    let lines = line_starts(&reg, &projects);
    let l = Ledger {
        proj,
        dest: &dest,
        lines: &lines,
        today: &clock::local_day(clock::now()),
        tags: &tags,
        runs: &legacy_runs,
        logs: &logs,
        deploys: &legacy_deploys,
    };
    emit_ledger(o.dry, &ledger_path, &l.render())?;
    let (ntags, nall) = (legacy_count(&tags), tags.len());
    println!(
        "{TOOL} {proj}: tags {ntags} legacy of {nall}, runs {}, logs copied {}, already archived {}, expired {}, failed {}, deployments {}, statuses not read {unread}",
        legacy_runs.len(),
        n.copied,
        n.kept,
        n.expired,
        n.failed,
        legacy_deploys.len()
    );
    Ok(i32::from(n.failed != 0 || unread != 0))
}

/// The gh filter for one page of Deployments: the fields the ledger shows, the payload's `build`
/// decoded whether the payload is an object or a JSON string.
const DEPLOY_JQ: &str = r#".[] | {id, environment, ref, description, creator: .creator.login, created_at,
          build: ((.payload // "") | if type == "string" then (fromjson? // {}) else . end | if type == "object" then .build // null else null end | if . == null then null else tostring end)}"#;

/// `origin_repo <dir> github.com`: owner/repo of the checkout's remote when it is on github.com,
/// else empty.
fn github_slug(repo: &str) -> String {
    match remote::name_url(repo) {
        Some(u) if remote::url_host(&u) == "github.com" => remote::url_repo(&u),
        _ => String::new(),
    }
}

/// `notes --profile <lab> path projects`, empty when it fails.
fn lab_root(lab: &str) -> String {
    let mut c = Command::new("notes");
    c.args(["--profile", lab, "path", "projects"])
        .stdin(Stdio::null());
    match crate::code_and_out(&mut c) {
        (0, out) => out.trim_end_matches('\n').to_string(),
        _ => String::new(),
    }
}

/// The release-state program: `$RELEASE_STATE`, else `release-state` beside this tool in
/// `.local/bin`. Run as a program, not in process: its `--fetch` lives in a private verb, and the
/// env var lets a caller point it at another build.
fn release_state() -> Result<String, String> {
    if let Some(p) = crate::env_set("RELEASE_STATE") {
        return Ok(p);
    }
    Ok(crate::front::local()?
        .join("bin/release-state")
        .to_string_lossy()
        .into_owned())
}

/// One `release-state` call's JSON rows; None when it fails or prints something that is no JSON.
fn provenance(rs: &str, args: &[String], stderr: Stdio) -> Option<Vec<Value>> {
    let mut c = Command::new(rs);
    c.args(args).stdin(Stdio::null()).stderr(stderr);
    match crate::code_and_out(&mut c) {
        (0, out) => json::slurp(&out, "release-state").ok(),
        _ => None,
    }
}

/// `timeout 30 gh api --paginate <ep> --jq <filter>`: each value it prints; None when it fails.
fn gh_pages(ep: &str, filter: &str) -> Option<Vec<Value>> {
    let mut c = Command::new("timeout");
    c.args([API_TIMEOUT, "gh", "api", "--paginate", ep, "--jq", filter])
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    match crate::code_and_out(&mut c) {
        (0, out) => Some(json::values(&out)),
        _ => None,
    }
}

/// A Deployment's newest status, `none` when it has none, `not read` when the call failed.
fn deploy_state(slug: &str, id: &str) -> String {
    let mut c = Command::new("timeout");
    c.args([API_TIMEOUT, "gh", "api"])
        .arg(format!("repos/{slug}/deployments/{id}/statuses?per_page=1"))
        .args(["--jq", ".[0].state // \"none\""])
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    match crate::code_and_out(&mut c) {
        (0, out) => out.trim_end_matches('\n').to_string(),
        _ => "not read".into(),
    }
}

/// `[ -w dir ]`: access(2) with W_OK, so it answers for this user as the shell's test does.
fn writable(dir: &str) -> bool {
    extern "C" {
        fn access(
            path: *const std::os::raw::c_char,
            mode: std::os::raw::c_int,
        ) -> std::os::raw::c_int;
    }
    const W_OK: std::os::raw::c_int = 2; // mechanism: POSIX unistd.h's write-permission bit
    let Ok(p) = std::ffi::CString::new(dir) else {
        return false;
    };
    // SAFETY: access only reads the NUL-terminated path we own.
    unsafe { access(p.as_ptr(), W_OK) == 0 }
}

#[derive(Default)]
struct Counts {
    copied: usize,
    kept: usize,
    expired: usize,
    failed: usize,
}

/// One legacy run's log: its word in the ledger, counted in `n`. A zip already there is kept, an
/// unfinished run has none yet, and a download is kept only when it is a zip (`PK`).
fn log_copy(
    o: &Opts,
    slug: &str,
    dest: &str,
    id: &str,
    status: &str,
    n: &mut Counts,
) -> &'static str {
    let f = format!("{dest}/{id}.zip");
    if status != "completed" {
        return "not finished";
    }
    if std::fs::metadata(&f).is_ok_and(|m| m.len() > 0) {
        n.kept += 1;
        return "archived";
    }
    if !o.logs || o.dry {
        return "not copied";
    }
    let part = format!("{f}.part");
    let err = download(slug, id, &part);
    if err.is_none() && starts_pk(&part) {
        let _ = std::fs::rename(&part, &f);
        n.copied += 1;
        return "archived";
    }
    let _ = std::fs::remove_file(&part);
    let err = err.unwrap_or_default();
    if err.contains("HTTP 404") || err.contains("HTTP 410") {
        n.expired += 1;
        return "expired";
    }
    n.failed += 1;
    let head = String::from_utf8_lossy(&err.as_bytes()[..err.len().min(200)]).into_owned();
    eprintln!(
        "{TOOL}: run {id}: log not copied: {}",
        head.trim_end_matches('\n')
    );
    "copy failed"
}

/// `timeout 300 gh api repos/<slug>/actions/runs/<id>/logs > <part>`: None on success, else its
/// stderr.
fn download(slug: &str, id: &str, part: &str) -> Option<String> {
    let Ok(file) = std::fs::File::create(part) else {
        return Some(String::new());
    };
    let mut c = Command::new("timeout");
    c.args([LOG_TIMEOUT, "gh", "api"])
        .arg(format!("repos/{slug}/actions/runs/{id}/logs"))
        .stdin(Stdio::null())
        .stdout(file);
    match crate::output(&mut c) {
        Ok(o) if o.status.success() => None,
        Ok(o) => Some(String::from_utf8_lossy(&o.stderr).into_owned()),
        Err(_) => Some(String::new()),
    }
}

/// The file's first two bytes are `PK`, a zip's.
fn starts_pk(path: &str) -> bool {
    let mut b = [0u8; 2];
    std::fs::File::open(path)
        .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut b))
        .is_ok_and(|()| &b == b"PK")
}

/// jq's `fromdate` on a value: None for a non-string or a string not `%Y-%m-%dT%H:%M:%SZ`.
fn fromdate(v: &Value) -> Option<i64> {
    v.as_str().and_then(|s| clock::from_utc_iso(s).ok())
}

/// `map({(.tag): .}) | add`: each tag's row, the last one read winning.
fn tag_map(tags: &[Value]) -> HashMap<String, Value> {
    tags.iter()
        .map(|t| (t.at("tag").text(), t.clone()))
        .collect()
}

/// The oldest `at` of <project>'s flow tags; None with no flow tag.
fn line_start(tags: &[Value], proj: &str) -> Option<f64> {
    tags.iter()
        .filter(|t| t.at("project").as_str() == Some(proj))
        .filter(|t| t.at("provenance").as_str() == Some("flow"))
        .filter_map(|t| t.at("at").as_f64())
        .reduce(f64::min)
}

/// The release workflows, each a file name the Actions API takes as an id: the repo project's
/// `buildWorkflows`, and each `deployWorkflows` file mapped to a `deployed: true` target of a
/// covered project (a store upload). A string value says why the file deploys nothing.
fn workflows(raw: &Value, repo_key: &str, covered: &[String]) -> Vec<String> {
    let trackers = raw.at("trackers");
    let stores: Vec<&Value> = trackers
        .entries()
        .iter()
        .filter(|(k, v)| matches!(v, Value::Obj(_)) && covered.iter().any(|p| p == k))
        .flat_map(|(_, v)| v.at("targets").items())
        .filter(|t| t.dig(&["pinned", "deployed"]) == &Value::Bool(true))
        .map(|t| t.at("id"))
        .collect();
    let r = trackers.at(repo_key);
    let mut files: Vec<Value> = r.at("buildWorkflows").items().to_vec();
    for (file, ids) in r.at("deployWorkflows").entries() {
        if matches!(ids, Value::Arr(_)) && ids.items().iter().any(|id| stores.contains(&id)) {
            files.push(json::text(file));
        }
    }
    json::unique(files)
        .iter()
        .filter_map(Value::as_str)
        .map(|f| f.rsplit('/').next().unwrap_or(f).to_string())
        .collect()
}

/// A run with its tag, project and provenance: a tag one of the projects owns gives its own;
/// another tag (another product's) leaves the run out; no tag is legacy before the line starts,
/// else `after the line start`. None too where jq's `fromdate` failed on its date.
fn classify(
    r: &Value,
    tagmap: &HashMap<String, Value>,
    start: Option<f64>,
    is_tag: &dyn Fn(&str) -> bool,
) -> Option<Value> {
    let b = r.or("branch", &json::text("")).text();
    let mut out = r.clone();
    if let Some(t) = tagmap.get(&b).filter(|t| t.truthy()) {
        out.put("tag", t.at("tag").clone());
        out.put("project", t.at("project").clone());
        out.put("provenance", t.at("provenance").clone());
        return Some(out);
    }
    if !b.is_empty() && is_tag(&b) {
        return None;
    }
    let pv = match start {
        None => "legacy",
        Some(s) if (fromdate(r.at("created_at"))? as f64) < s => "legacy",
        Some(_) => "after the line start",
    };
    out.put("tag", Value::Null);
    out.put("project", Value::Null);
    out.put("provenance", json::text(pv));
    Some(out)
}

/// Every target id with the project whose tracker records it, a later tracker winning.
fn owners(raw: &Value) -> HashMap<String, String> {
    let mut own = HashMap::new();
    for (p, t) in raw.at("trackers").entries() {
        if !matches!(t, Value::Obj(_)) {
            continue;
        }
        for target in t.at("targets").items() {
            own.insert(target.at("id").text(), p.clone());
        }
    }
    own
}

/// A Deployment with its `version` (the description, else the ref) and `project`: the owner of
/// its environment's target, else of its version's tag, else the repo project.
fn deploy_row(
    mut d: Value,
    own: &HashMap<String, String>,
    tagmap: &HashMap<String, Value>,
    repo_key: &str,
) -> Value {
    let desc = d.at("description");
    let v = if desc.truthy() && desc != &json::text("") {
        desc.clone()
    } else {
        d.at("ref").clone()
    };
    let by_tag = || {
        v.as_str()
            .and_then(|v| tagmap.get(v))
            .map(|t| t.at("project"))
            .filter(|p| p.truthy())
            .cloned()
    };
    let project = d
        .at("environment")
        .as_str()
        .and_then(|e| own.get(e))
        .map(|p| json::text(p))
        .or_else(by_tag)
        .unwrap_or_else(|| json::text(repo_key));
    d.put("version", v);
    d.put("project", project);
    d
}

/// The `<value> <epoch>` words `provenance --dated` takes for project `p`'s Deployments: each
/// distinct pair once, in jq's `unique` order; a version holding a tab or newline is no word.
fn dated_pairs(deploys: &[Value], epochs: &[i64], p: &str) -> Vec<String> {
    let pairs: Vec<Value> = deploys
        .iter()
        .zip(epochs)
        .filter(|(d, _)| d.at("project").as_str() == Some(p))
        .filter(|(d, _)| {
            let v = d.at("version").text();
            !v.is_empty() && !v.contains(['\t', '\n'])
        })
        .map(|(d, at)| {
            Value::Arr(vec![
                json::text(&d.at("version").text()),
                Value::Num(*at as f64),
            ])
        })
        .collect();
    json::unique(pairs)
        .iter()
        .flat_map(|p| p.items().iter().map(Value::text).collect::<Vec<_>>())
        .collect()
}

/// The key a Deployment's provenance is filed under: project, version and epoch, tab-separated.
fn deploy_key(d: &Value, at: i64) -> String {
    format!(
        "{}\t{}\t{}",
        d.at("project").text(),
        d.at("version").text(),
        json::num(at as f64)
    )
}

/// `sort_by(.created_at) | reverse`.
fn newest_first(rows: Vec<Value>) -> Vec<Value> {
    let mut v = json::sort_by(rows, |r| r.at("created_at").clone());
    v.reverse();
    v
}

fn legacy_count(rows: &[Value]) -> usize {
    rows.iter()
        .filter(|r| r.at("provenance").as_str() == Some("legacy"))
        .count()
}

/// jq's `.[0:10]` interpolated: a string's first ten characters, anything else as jq shows it.
fn first10(v: &Value) -> String {
    match v {
        Value::Str(s) => s.chars().take(10).collect(),
        other => other.text(),
    }
}

/// What versions/legacy.md holds.
struct Ledger<'a> {
    proj: &'a str,
    dest: &'a str,
    lines: &'a str,
    today: &'a str,
    tags: &'a [Value],
    runs: &'a [Value],
    logs: &'a [(String, String)],
    deploys: &'a [Value],
}

impl Ledger<'_> {
    /// The ledger text: header, then the tags, runs and Deployments tables.
    fn render(&self) -> String {
        let mut out = self.header();
        self.tags_table(&mut out);
        self.runs_table(&mut out);
        self.deploys_table(&mut out);
        out.push(String::new());
        out.join("\n")
    }

    /// The title, provenance note, summary line and the Tags table head.
    fn header(&self) -> Vec<String> {
        let (proj, dest) = (self.proj, self.dest);
        let nlogs = self.logs.iter().filter(|(_, w)| w == "archived").count();
        vec![
            format!("# Legacy releases: {proj}"),
            String::new(),
            format!("<!-- written by release-legacy-archive {proj}; rerun it, never edit this file by hand -->"),
            format!("Releases that did not go through the release flow, kept as history (dotfiles docs/operations/release-state.md, Provenance): {}. Run logs: `{dest}/<run>.zip`.", self.lines),
            String::new(),
            format!(
                "Written {}: {} legacy tags of {}, {} release runs ({nlogs} logs archived), {} Deployments.",
                self.today,
                legacy_count(self.tags),
                self.tags.len(),
                self.runs.len(),
                self.deploys.len()
            ),
            String::new(),
            "## Tags".into(),
            String::new(),
            "| Tag | Project | Tagger | Date | Commit |".into(),
            "|---|---|---|---|---|".into(),
        ]
    }

    /// One row per legacy tag, newest first.
    fn tags_table(&self, out: &mut Vec<String>) {
        let legacy: Vec<Value> = self
            .tags
            .iter()
            .filter(|t| t.at("provenance").as_str() == Some("legacy"))
            .cloned()
            .collect();
        let mut legacy = json::sort_by(legacy, |t| t.at("at").clone());
        legacy.reverse();
        let lightweight = json::text("lightweight");
        for t in &legacy {
            let at = t.at("at");
            let day = match at.as_f64() {
                Some(n) => clock::utc_z(n as i64)[..10].to_string(),
                None if at.truthy() => at.text(),
                None => "-".into(),
            };
            let sha = t.at("sha");
            let sha = if sha.truthy() {
                first10(sha)
            } else {
                String::new()
            };
            out.push(format!(
                "| {} | {} | {} | {day} | {sha} |",
                t.at("tag").text(),
                t.at("project").text(),
                t.or("tagger", &lightweight).text()
            ));
        }
    }

    /// The Release runs section: heading, table head and one row per legacy run.
    fn runs_table(&self, out: &mut Vec<String>) {
        out.extend([
            String::new(),
            "## Release runs".into(),
            String::new(),
            "| Run | Workflow | Tag | Event | Result | Date | Log |".into(),
            "|---|---|---|---|---|---|---|".into(),
        ]);
        let logs: HashMap<&str, &str> = self
            .logs
            .iter()
            .map(|(id, w)| (id.as_str(), w.as_str()))
            .collect();
        for r in self.runs {
            let id = r.at("id").text();
            let tag = match r.at("tag") {
                t if t.truthy() => t.text(),
                _ => format!("none ({})", json::or_dash(r.at("branch"))),
            };
            out.push(format!(
                "| [{id}]({}) | {} | {tag} | {} | {} | {} | {} |",
                r.at("url").text(),
                r.at("workflow").text(),
                r.at("event").text(),
                r.or("conclusion", r.at("status")).text(),
                first10(r.at("created_at")),
                logs.get(id.as_str()).copied().unwrap_or("-")
            ));
        }
    }

    /// The Deployments section: heading, table head and one row per legacy Deployment.
    fn deploys_table(&self, out: &mut Vec<String>) {
        out.extend([
            String::new(),
            "## Deployments".into(),
            String::new(),
            "| Environment | Version | Creator | Date | State | Build |".into(),
            "|---|---|---|---|---|---|".into(),
        ]);
        for d in self.deploys {
            out.push(format!(
                "| {} | {} | {} | {} | {} | {} |",
                d.at("environment").text(),
                d.at("version").text(),
                json::or_dash(d.at("creator")),
                first10(d.at("created_at")),
                d.at("state").text().to_ascii_lowercase(),
                json::or_dash(d.at("build"))
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_arguments_are_two_flags_and_one_project() {
        assert_eq!(
            parse_args(&args(&["--dry-run", "game"])),
            Ok(Opts {
                dry: true,
                logs: true,
                proj: "game".into()
            })
        );
        assert!(!parse_args(&args(&["--no-logs", "g"])).unwrap().logs);
        assert_eq!(parse_args(&args(&["-h"])), Err(0));
        assert_eq!(parse_args(&args(&["--nope", "g"])), Err(2));
        assert_eq!(parse_args(&args(&["a", "b"])), Err(2));
        assert_eq!(parse_args(&args(&[])), Err(2));
    }

    fn map() -> Value {
        v(r#"{"trackers": {
          "game": {"buildWorkflows": [".github/workflows/release.yml"],
            "deployWorkflows": {".github/workflows/steam.yml": ["kart-steam-beta"],
              ".github/workflows/shots.yml": ["game-gallery"], ".github/workflows/record.yml": "nothing"},
            "targets": [{"id": "game-gallery", "pinned": {"image": "x"}}]},
          "kart": {"repo": "game", "targets": [{"id": "kart-steam-beta", "pinned": {"deployed": true}}]},
          "web": {"targets": [{"id": "web-prod", "pinned": {"deployed": true}}]},
          "note": "a comment"}}"#)
    }

    #[test]
    fn release_workflows_are_the_builds_and_the_store_uploads_of_covered_projects() {
        let covered = args(&["game", "kart"]);
        assert_eq!(
            workflows(&map(), "game", &covered),
            ["release.yml", "steam.yml"]
        );
        // With kart not covered, its store upload is not a release of this ledger.
        assert_eq!(workflows(&map(), "game", &args(&["game"])), ["release.yml"]);
    }

    #[test]
    fn a_run_takes_its_tags_provenance_else_the_line_start_decides() {
        let tagmap = tag_map(&[v(
            r#"{"tag":"v1.0.0","at":100,"provenance":"flow","project":"game"}"#,
        )]);
        let never = |_: &str| false;
        let run = |b: &str, at: &str| {
            v(&format!(
                r#"{{"id":1,"branch":"{b}","created_at":"{at}","status":"completed"}}"#
            ))
        };
        let pv = |r: Option<Value>| r.map(|r| r.at("provenance").text());
        let tagged = classify(
            &run("v1.0.0", "2026-01-01T00:00:00Z"),
            &tagmap,
            Some(5.0),
            &never,
        );
        assert_eq!(pv(tagged), Some("flow".into()));
        assert_eq!(
            pv(classify(
                &run("main", "1970-01-01T00:00:01Z"),
                &tagmap,
                Some(5.0),
                &never
            )),
            Some("legacy".into())
        );
        assert_eq!(
            pv(classify(
                &run("main", "1970-01-01T00:00:09Z"),
                &tagmap,
                Some(5.0),
                &never
            )),
            Some("after the line start".into())
        );
        assert_eq!(
            pv(classify(
                &run("main", "2030-01-01T00:00:00Z"),
                &tagmap,
                None,
                &never
            )),
            Some("legacy".into())
        );
        // Another product's tag leaves the run out.
        let any = |_: &str| true;
        assert_eq!(
            pv(classify(&run("other-v2", "x"), &tagmap, None, &any)),
            None
        );
    }

    #[test]
    fn a_deployment_goes_to_its_targets_owner_else_its_tags_else_the_repo() {
        let own = owners(&map());
        let tagmap = tag_map(&[v(r#"{"tag":"v1.1.0-puzzle1","project":"puzzle"}"#)]);
        let row = |s: &str| deploy_row(v(s), &own, &tagmap, "game");
        let d = row(r#"{"environment":"kart-steam-beta","ref":"abc","description":""}"#);
        assert_eq!(
            (d.at("version").text(), d.at("project").text()),
            ("abc".into(), "kart".into())
        );
        let d = row(r#"{"environment":"steam","ref":"r","description":"v1.1.0-puzzle1"}"#);
        assert_eq!(d.at("project").text(), "puzzle");
        let d = row(r#"{"environment":"cut","ref":"v9","description":null}"#);
        assert_eq!(
            (d.at("version").text(), d.at("project").text()),
            ("v9".into(), "game".into())
        );
    }

    #[test]
    fn dated_pairs_are_unique_and_skip_a_version_with_a_tab() {
        let ds = vec![
            v(r#"{"project":"kart","version":"b"}"#),
            v(r#"{"project":"kart","version":"a"}"#),
            v(r#"{"project":"kart","version":"b"}"#),
            v(r#"{"project":"kart","version":"x\ty"}"#),
            v(r#"{"project":"game","version":"c"}"#),
        ];
        assert_eq!(
            dated_pairs(&ds, &[2, 1, 2, 3, 4], "kart"),
            ["a", "1", "b", "2"]
        );
        assert_eq!(deploy_key(&ds[0], 2), "kart\tb\t2");
    }

    #[test]
    fn the_ledger_renders_each_table_as_the_bash_did() {
        let tags = vec![
            v(
                r#"{"tag":"v0.9.0","project":"game","tagger":"Kenneth","at":1761991200,"sha":"0123456789abcdef","provenance":"legacy"}"#,
            ),
            v(
                r#"{"tag":"v0.8.0","project":"game","tagger":null,"at":null,"sha":null,"provenance":"legacy"}"#,
            ),
            v(r#"{"tag":"v1.0.0","project":"game","at":1762768800,"provenance":"flow"}"#),
        ];
        let runs = vec![v(
            r#"{"id":13,"workflow":"release.yml","branch":"main","event":"push","status":"completed","conclusion":null,"created_at":"2026-11-05T10:00:00Z","url":"https://x/13","tag":null}"#,
        )];
        let logs = vec![("13".to_string(), "expired".to_string())];
        let deploys = vec![v(
            r#"{"environment":"steam","version":"v0.9.0","creator":null,"created_at":"2026-11-04T10:00:00Z","state":"SUCCESS","build":null}"#,
        )];
        let l = Ledger {
            proj: "game",
            dest: "/nas/game",
            lines: "game starts its line at v1.0.0",
            today: "2026-12-28",
            tags: &tags,
            runs: &runs,
            logs: &logs,
            deploys: &deploys,
        };
        let want = "# Legacy releases: game\n\n\
<!-- written by release-legacy-archive game; rerun it, never edit this file by hand -->\n\
Releases that did not go through the release flow, kept as history (dotfiles docs/operations/release-state.md, Provenance): game starts its line at v1.0.0. Run logs: `/nas/game/<run>.zip`.\n\n\
Written 2026-12-28: 2 legacy tags of 3, 1 release runs (0 logs archived), 1 Deployments.\n\n\
## Tags\n\n\
| Tag | Project | Tagger | Date | Commit |\n|---|---|---|---|---|\n\
| v0.9.0 | game | Kenneth | 2025-11-01 | 0123456789 |\n\
| v0.8.0 | game | lightweight | - |  |\n\n\
## Release runs\n\n\
| Run | Workflow | Tag | Event | Result | Date | Log |\n|---|---|---|---|---|---|---|\n\
| [13](https://x/13) | release.yml | none (main) | push | completed | 2026-11-05 | expired |\n\n\
## Deployments\n\n\
| Environment | Version | Creator | Date | State | Build |\n|---|---|---|---|---|---|\n\
| steam | v0.9.0 | - | 2026-11-04 | success | - |\n";
        assert_eq!(l.render(), want);
    }
}
