//! canary start, score and verify: a checkout moved to a task's base, the run's oracle laid over it
//! and scored, then the checkout put back; verify runs each oracle at base and with its answer in a
//! throwaway worktree. Every git call is `git -C <tree>`, as the bash ran them.

use super::{say, Env};
use crate::bench::kpi;
use crate::shepherd::rows::s;
use fleet_base::json::{self, Value};
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// `git -C dir args`: stdout less its trailing newline when it exits 0.
fn git(dir: &Path, args: &[&str]) -> Option<String> {
    agent_core::forge::remote::git(&dir.to_string_lossy(), args)
}

/// `git -C dir args`, its output dropped (stderr to `log` when given): whether it exited 0.
fn git_ok(dir: &Path, args: &[&str], log: Option<&Path>) -> bool {
    let err = log
        .and_then(|l| append_to(l).ok())
        .map_or(Stdio::null(), Stdio::from);
    fleet_base::status(
        Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(err),
    )
    .is_ok_and(|s| s.success())
}

fn append_to(p: &Path) -> std::io::Result<File> {
    OpenOptions::new().create(true).append(true).open(p)
}

fn note(log: &Path, line: &str) {
    let _ = agent_core::files::append(log, &format!("{line}\n"));
}

/// An exit status as bash reads it: the code, 128 plus a killing signal, 127 for one never started.
fn code(s: std::io::Result<std::process::ExitStatus>) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    match s {
        Ok(s) => s.code().unwrap_or_else(|| 128 + s.signal().unwrap_or(0)),
        Err(_) => 127,
    }
}

fn strs(v: &Value) -> Vec<String> {
    match v {
        Value::Arr(a) => a.iter().map(|x| s(x).to_string()).collect(),
        _ => Vec::new(),
    }
}

/// The one task an id names, said when it is none.
fn task(env: &Env, id: &str) -> Option<Value> {
    match env.tasks(&[id.to_string()]) {
        Ok(t) => t.into_iter().next(),
        Err(e) => {
            say(&e);
            None
        }
    }
}

/// canary_script: an answer-key script in the oracles dir, a bare non-empty file (`bash -s` on an
/// empty stdin exits 0, which would score every run a pass).
fn script(env: &Env, name: &str) -> Result<PathBuf, String> {
    let p = env.oracles.join(name);
    let bare = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
    match bare && fs::metadata(&p).is_ok_and(|m| m.is_file() && m.len() > 0) {
        true => Ok(p),
        false => Err(format!(
            "fleet-bench: canary: no oracle script {name} in {}",
            env.oracles.display()
        )),
    }
}

/// canary_vendor: the tree's tests/vendor made a link to its main checkout's (bats and its helpers:
/// gitignored, and the lane sandbox has no network to fetch them). Whatever stood there goes, so a
/// tests/vendor the run made can neither hide bats from the oracle nor stand in one of its own
/// (ar-3777). Nothing to do when the main checkout has no bats, when the tree is that checkout, or
/// when the base tracks files under tests/vendor. An older base ignores only `tests/vendor/`, which a
/// link does not match, so the link goes in the repo's info/exclude there.
pub(super) fn vendor(tree: &Path, base: &str) -> Result<(), String> {
    let Some(main) = agent_core::forge::remote::main_checkout(&tree.to_string_lossy()) else {
        return Ok(());
    };
    let Ok(src) = fs::canonicalize(main.join("tests/vendor")) else {
        return Ok(());
    };
    let bats = src.join("bats-core/bin/bats");
    if !agent_core::paths::executable(&bats) {
        return Ok(());
    }
    let v = tree.join("tests/vendor");
    let here = fs::canonicalize(&v).ok();
    if here.as_deref() == Some(src.as_path())
        || !git(
            tree,
            &["ls-tree", "--name-only", base, "--", "tests/vendor"],
        )
        .unwrap_or_default()
        .is_empty()
    {
        return Ok(());
    }
    let err = |e: std::io::Error| format!("{}: {e}", v.display());
    match fs::symlink_metadata(&v) {
        Ok(m) if m.is_dir() => fs::remove_dir_all(&v).map_err(err)?,
        Ok(_) => fs::remove_file(&v).map_err(err)?,
        Err(_) => {}
    }
    fs::create_dir_all(tree.join("tests")).map_err(err)?;
    std::os::unix::fs::symlink(&src, &v).map_err(err)?;
    if git_ok(tree, &["check-ignore", "-q", "tests/vendor"], None) {
        return Ok(());
    }
    let ex = git(
        tree,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "info/exclude",
        ],
    )
    .ok_or("git could not name info/exclude")?;
    let ex = PathBuf::from(ex);
    if let Some(d) = ex.parent() {
        fs::create_dir_all(d).map_err(err)?;
    }
    agent_core::files::append(&ex, "tests/vendor\n").map_err(err)
}

/// canary_oracle: the oracle paths laid from merge over the tree (a task with a merge and paths),
/// its command run there under the timeout (inside the wrap when set), its oracle.script on stdin
/// when it has one; its exit, 98 when the overlay or the script fails or the command is a
/// tests/vendor runner the tree lacks: a broken task or an oracle that could not run, not a failed
/// session.
fn oracle(env: &Env, t: &Value, tree: &Path, log: &Path) -> i32 {
    let merge = s(t.at("merge"));
    let paths = strs(t.at("oracle").at("paths"));
    if !merge.is_empty() && !paths.is_empty() {
        let mut args = vec!["checkout", "-q", merge, "--"];
        args.extend(paths.iter().map(String::as_str));
        if !git_ok(tree, &args, Some(log)) {
            return 98;
        }
    }
    let cmd = strs(t.at("oracle").at("cmd"));
    let first = cmd.first().map_or("", String::as_str);
    if first.starts_with("tests/vendor/") && !agent_core::paths::executable(&tree.join(first)) {
        note(
            log,
            &format!("oracle: {first} is missing, so the oracle could not run"),
        );
        return 98;
    }
    let stdin = match s(t.at("oracle").at("script")) {
        "" => None,
        name => match script(env, name) {
            Ok(p) => Some(p),
            Err(e) => {
                note(log, &e);
                return 98;
            }
        },
    };
    let mut c = Command::new("timeout");
    c.arg(&env.timeout);
    if !env.wrap.is_empty() {
        c.args(["bash", "-c", &format!("{} \"$@\"", env.wrap), "oracle"]);
    }
    c.args(&cmd);
    run_in(c, tree, stdin.as_deref(), log)
}

/// A command run in `tree` with `stdin` (none: /dev/null), its stdout and stderr appended to the log.
fn run_in(mut c: Command, tree: &Path, stdin: Option<&Path>, log: &Path) -> i32 {
    let (Ok(out), Ok(err)) = (append_to(log), append_to(log)) else {
        return 127;
    };
    let input = match stdin.map(File::open) {
        None => Stdio::null(),
        Some(Ok(f)) => Stdio::from(f),
        Some(Err(_)) => return 1,
    };
    code(fleet_base::status(
        c.current_dir(tree).stdin(input).stdout(out).stderr(err),
    ))
}

/// canary_answer: the task's known answer written into the tree: its merge for a task that has one
/// (the whole tree), else oracle.answer's script run there.
fn answer(env: &Env, t: &Value, tree: &Path, log: &Path) -> i32 {
    let merge = s(t.at("merge"));
    if !merge.is_empty() {
        let mut c = Command::new("git");
        c.arg("-C")
            .arg(tree)
            .args(["checkout", "-q", "-f", "--detach", merge]);
        let err = append_to(log).map_or(Stdio::null(), Stdio::from);
        let rc = code(fleet_base::status(c.stdin(Stdio::null()).stderr(err)));
        if rc != 0 {
            return rc;
        }
        let mut c = Command::new("git");
        c.arg("-C").arg(tree).args(["clean", "-qfd"]);
        return code(fleet_base::status(c.stdin(Stdio::null())));
    }
    let ans = t.at("oracle").at("answer");
    let script = match script(env, s(ans.at("script"))) {
        Ok(p) => p,
        Err(e) => {
            note(log, &e);
            return 98;
        }
    };
    let cmd = strs(ans.at("cmd"));
    let Some((first, rest)) = cmd.split_first() else {
        return 127;
    };
    let mut c = Command::new(first);
    c.args(rest);
    run_in(c, tree, Some(&script), log)
}

/// canary_lane: {harness, model, effort, end_reason, context, session_id} of the run scoring now.
/// Harness and model from what the launcher started (fleet-dispatch's tail: a run that ends in
/// seconds scores before the start records them on the item), else from its queue item; effort,
/// end_reason and context from the item. With no item the harness is codex when CODEX_THREAD_ID is
/// set, else claude. The session is that harness's own id, else the newest one on the item.
fn lane(env: &Env) -> Value {
    let item = match env.item.as_str() {
        "" => Value::Null,
        it => env
            .queue
            .item(it)
            .and_then(|t| {
                json::values(&t)
                    .into_iter()
                    .find(|v| matches!(v, Value::Obj(_)))
            })
            .unwrap_or(Value::Null),
    };
    let nz = |v: &Value| match v {
        Value::Str(x) if x.is_empty() => Value::Null,
        v => v.clone(),
    };
    let text = |x: &str| match x {
        "" => Value::Null,
        x => Value::Str(x.into()),
    };
    let (cx, cl) = (
        super::var("CODEX_THREAD_ID"),
        super::var("CLAUDE_CODE_SESSION_ID"),
    );
    let default = Value::Str(if cx.is_empty() { "claude" } else { "codex" }.into());
    let harness = match text(&env.harness) {
        Value::Null => item.or("agent", &default).clone(),
        h => h,
    };
    let model = match text(&env.model) {
        Value::Null => nz(item.at("model")),
        m => m,
    };
    let own = match harness.as_str() {
        Some("claude") => cl,
        Some("codex") => cx,
        _ => String::new(),
    };
    let session = match text(&own) {
        Value::Null => match item.at("sessions") {
            Value::Str(all) => text(all.split(' ').rfind(|x| !x.is_empty()).unwrap_or("")),
            _ => Value::Null,
        },
        v => v,
    };
    Value::obj(vec![
        ("harness", harness),
        ("model", model),
        ("effort", nz(item.at("effort"))),
        ("end_reason", nz(item.at("end_reason"))),
        ("context", nz(item.at("context"))),
        ("session_id", session),
    ])
}

/// A claude run's transcript so far (score runs inside the session); none for another harness or a
/// transcript not found.
fn transcript(lane: &Value) -> Option<String> {
    let sid = s(lane.at("session_id"));
    if lane.at("harness").as_str() != Some("claude") || sid.is_empty() {
        return None;
    }
    let text = agent_core::session::transcript(sid).and_then(|p| fs::read(p).ok())?;
    Some(String::from_utf8_lossy(&text).into_owned())
}

/// canary_opened: the instruction text a claude run opened: each .md path a Read named or a Bash
/// command line named (no glob or regex), and `skill:<name>` for each Skill call, sorted and
/// unique; null with no transcript. The leak audit of the context conditions; the main thread only.
fn opened(text: Option<&str>) -> Value {
    let Some(text) = text else {
        return Value::Null;
    };
    let mut out = opened_in(text);
    out.sort();
    out.dedup();
    Value::Arr(out.into_iter().map(Value::Str).collect())
}

/// The Claude Code version the run's main thread last answered on (each transcript line's
/// `version`), so a model comparison reads under one version (`canary list --by
/// harness,model,version`); null with no transcript or none recorded.
fn cc_version(text: Option<&str>) -> Value {
    text.and_then(|t| {
        t.lines()
            .filter_map(json::parse)
            .filter(|v| v.at("type").as_str() == Some("assistant") && !v.at("isSidechain").truthy())
            .filter_map(|v| v.at("version").as_str().map(String::from))
            .next_back()
    })
    .filter(|v| !v.is_empty())
    .map_or(Value::Null, Value::Str)
}

/// Each name the transcript's tool calls open, unsorted.
fn opened_in(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for v in text.lines().filter_map(json::parse) {
        if v.at("type").as_str() != Some("assistant") {
            continue;
        }
        let Value::Arr(content) = v.at("message").at("content") else {
            continue;
        };
        for c in content
            .iter()
            .filter(|c| c.at("type").as_str() == Some("tool_use"))
        {
            let input = c.at("input");
            match c.at("name").as_str() {
                Some("Read") => {
                    let f = s(input.at("file_path"));
                    if f.ends_with(".md") {
                        out.push(f.to_string());
                    }
                }
                Some("Skill") => {
                    let q = Value::Str("?".into());
                    let name = match input.or("skill", &q) {
                        Value::Str(x) => x.clone(),
                        v => v.to_json(),
                    };
                    out.push(format!("skill:{name}"));
                }
                Some("Bash") => out.extend(md_paths(s(input.at("command")))),
                _ => {}
            }
        }
    }
    out.retain(|p| !p.contains('*') && !p.contains('\\'));
    out
}

/// jq's `scan("[^\\s\"'`;|&()<>=]+\\.md(?![\\w.])")`: in each run of path characters, the longest
/// prefix that ends in `.md` with no word character or dot after it.
fn md_paths(cmd: &str) -> Vec<String> {
    let stop = |c: char| c.is_whitespace() || "\"'`;|&()<>=".contains(c);
    let word = |c: char| c.is_alphanumeric() || c == '_' || c == '.';
    cmd.split(stop)
        .filter_map(|run| {
            run.match_indices(".md")
                .map(|(i, _)| i + 3)
                .filter(|&e| !run[e..].starts_with(word))
                .last()
                .map(|e| run[..e].to_string())
        })
        .collect()
}

/// canary_mark: the file in the tree's own git dir that holds `<place>\t<base sha>`.
fn mark(tree: &Path) -> Option<PathBuf> {
    git(
        tree,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "fleet-bench-canary",
        ],
    )
    .map(PathBuf::from)
}

/// canary_kept: the directory in the tree's git dir that holds what start moved aside.
fn kept(tree: &Path) -> Option<PathBuf> {
    git(
        tree,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "fleet-bench-canary-kept",
        ],
    )
    .map(PathBuf::from)
}

fn list_of(kept: &Path) -> PathBuf {
    PathBuf::from(format!("{}.list", kept.display()))
}

/// canary_kept_note: what the marked tree's line adds when start moved ignored files aside.
fn kept_note(tree: &Path) -> String {
    match kept(tree) {
        Some(k) if fs::metadata(list_of(&k)).is_ok_and(|m| m.len() > 0) => format!(
            "; the ignored files canary start moved aside wait in {}",
            k.display()
        ),
        _ => String::new(),
    }
}

/// canary_marked: the place start found the tree at, while its record names the commit the tree is
/// detached at now; none for no record or a stale one (a tree that has moved since, ar-5935).
fn marked(tree: &Path) -> Option<String> {
    let text = fs::read_to_string(mark(tree)?).ok()?;
    let line = text.lines().next()?;
    let (place, sha) = line.split_once('\t').unwrap_or((line, ""));
    let sha = sha.split('\t').next().unwrap_or("");
    let detached = !git_ok(tree, &["symbolic-ref", "-q", "HEAD"], None);
    (!place.is_empty() && detached && git(tree, &["rev-parse", "HEAD"]).as_deref() == Some(sha))
        .then(|| place.to_string())
}

/// canary_restore: the tree checked out at `place` (a branch it attaches, else a commit, detached),
/// what start moved aside back in it, and its mark removed; false when the checkout fails, the mark kept.
fn restore(tree: &Path, place: &str) -> bool {
    let branch = format!("refs/heads/{place}");
    let ok = if git_ok(tree, &["show-ref", "--verify", "-q", &branch], None) {
        git_status(tree, &["checkout", "-q", place, "--"])
    } else {
        git_status(tree, &["checkout", "-q", "--detach", place, "--"])
    };
    if !ok {
        return false;
    }
    unkeep(tree);
    if let Some(m) = mark(tree) {
        let _ = fs::remove_file(m);
    }
    true
}

/// A git call whose stderr shows, as the bash's did.
fn git_status(tree: &Path, args: &[&str]) -> bool {
    fleet_base::status(
        Command::new("git")
            .arg("-C")
            .arg(tree)
            .args(args)
            .stdin(Stdio::null()),
    )
    .is_ok_and(|s| s.success())
}

fn mv(from: &Path, to: &Path) -> bool {
    to.parent().is_none_or(|d| fs::create_dir_all(d).is_ok())
        && fleet_base::status(Command::new("mv").arg("--").args([from, to]))
            .is_ok_and(|s| s.success())
}

/// canary_unkeep: each path start moved aside moved back into the tree and the kept dir removed; a
/// path the tree holds again stays in the kept dir, said.
fn unkeep(tree: &Path) {
    let Some(k) = kept(tree) else { return };
    let list = list_of(&k);
    let Ok(names) = fs::read(&list) else { return };
    let mut left = false;
    for p in names.split(|&b| b == 0).filter(|p| !p.is_empty()) {
        let p = String::from_utf8_lossy(p);
        let back = tree.join(&*p);
        if fs::symlink_metadata(&back).is_ok() || !mv(&k.join(&*p), &back) {
            say(&format!(
                "canary: could not move {p} back into {}, so it stays in {}",
                tree.display(),
                k.display()
            ));
            left = true;
        }
    }
    if !left {
        let _ = fs::remove_dir_all(&k);
        let _ = fs::remove_file(&list);
    }
}

/// Whether a `.git` entry is anywhere under `dir` (itself included).
fn has_git(dir: &Path) -> bool {
    let Ok(rd) = fs::read_dir(dir) else {
        return false;
    };
    rd.flatten().any(|e| {
        e.file_name() == ".git" || (e.file_type().is_ok_and(|t| t.is_dir()) && has_git(&e.path()))
    })
}

/// `find dir -depth -type d -empty -delete`.
fn drop_empty(dir: &Path) {
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                drop_empty(&e.path());
            }
        }
    }
    let _ = fs::remove_dir(dir);
}

/// canary_clear_ignored: each ignored path (HEAD's, listed before the checkout) inside a left path
/// moved to the kept dir, then the left paths' emptied directories removed, as the checkout would
/// have. A .git anywhere under a left path (a submodule's copy, a repo) moves nothing.
fn clear_ignored(top: &Path, left: &[String], ign: &[String]) -> bool {
    if left.iter().any(|l| has_git(&top.join(l))) {
        return false;
    }
    let moved: Vec<&str> = left
        .iter()
        .flat_map(|l| {
            ign.iter()
                .map(|p| p.trim_end_matches('/'))
                .filter(move |p| {
                    *p == l
                        || p.strip_prefix(l.as_str())
                            .is_some_and(|r| r.starts_with('/'))
                })
        })
        .collect();
    let Some(k) = kept(top).filter(|_| !moved.is_empty()) else {
        return false;
    };
    for p in moved {
        let ok = mv(&top.join(p), &k.join(p))
            && agent_core::files::append(&list_of(&k), &format!("{p}\0")).is_ok();
        if !ok {
            say(&format!(
                "canary start: could not move {}/{p} aside to {}",
                top.display(),
                k.display()
            ));
            return false;
        }
    }
    for l in left {
        if top.join(l).is_dir() {
            drop_empty(&top.join(l));
        }
    }
    true
}

/// Untracked entries of the tree (directories as `dir/`), unquoted.
fn untracked(tree: &Path) -> Vec<String> {
    git(
        tree,
        &[
            "-c",
            "core.quotePath=false",
            "ls-files",
            "--others",
            "--exclude-standard",
            "--directory",
        ],
    )
    .unwrap_or_default()
    .lines()
    .filter(|l| !l.is_empty())
    .map(str::to_string)
    .collect()
}

/// canary_left: each path untracked in the tree now that commit `from` tracked.
fn left_of(tree: &Path, from: &str) -> Vec<String> {
    untracked(tree)
        .into_iter()
        .map(|p| p.trim_end_matches('/').to_string())
        .filter(|p| {
            !git(tree, &["ls-tree", "--name-only", from, "--", p])
                .unwrap_or_default()
                .is_empty()
        })
        .collect()
}

fn short(base: &str) -> &str {
    base.get(..10).unwrap_or(base)
}

fn toplevel() -> Option<PathBuf> {
    git(Path::new(""), &["rev-parse", "--show-toplevel"]).map(PathBuf::from)
}

/// canary start <id>: the session's own worktree, clean, moved to the task's base (detached),
/// tests/vendor linked in. The caller's place (its branch, else its commit) is kept in the tree's
/// own git dir for score to put back (ar-5935); a second start keeps the first one's. A base that
/// leaves untracked a path HEAD tracks is refused and the tree put back (a populated submodule at a
/// base before it was one, ar-5933); files HEAD ignored in such a directory are moved aside first
/// (ar-9660), and restore moves them back.
pub(super) fn start(env: &Env, args: &[String]) -> i32 {
    let Some(id) = args.first().filter(|i| !i.is_empty()) else {
        say("usage: fleet-bench canary start <id>");
        return 2;
    };
    let Some(t) = task(env, id) else { return 2 };
    let Some(top) = toplevel() else {
        say("canary start: not in a git worktree");
        return 2;
    };
    let td = top.display();
    let base = s(t.at("base")).to_string();
    let commit = format!("{base}^{{commit}}");
    if !git_ok(&top, &["cat-file", "-e", &commit], None) {
        say(&format!("canary start: {td} has no commit {base}"));
        return 2;
    }
    if !git(&top, &["status", "--porcelain"])
        .unwrap_or_default()
        .is_empty()
    {
        say(&format!("canary start: {td} has uncommitted changes"));
        return 2;
    }
    let Some((mk, orig)) = record_orig(&top, &commit) else {
        return 1;
    };
    let Some(from) = git(&top, &["rev-parse", "HEAD"]) else {
        return 1;
    };
    // Listed before the checkout, while the .gitignore that ignores them is still in the tree.
    let ign = ignored(&top);
    if !git_status(&top, &["checkout", "-q", "--detach", &base]) {
        let _ = fs::remove_file(&mk);
        return 1;
    }
    match arrive(&top, &base, &from, &orig, &ign) {
        0 => {}
        rc => return rc,
    }
    println!(
        "canary {id}: {td} is at {}\n{}",
        short(&base),
        s(t.at("task"))
    );
    0
}

/// Where the caller stands, recorded in the tree's git dir with the base's commit before the
/// checkout, so a start killed between the two still knows where to go back to: the mark's path and
/// the place.
fn record_orig(top: &Path, commit: &str) -> Option<(PathBuf, String)> {
    let mk = mark(top)?;
    // A record counts only while HEAD is the base it was left at, detached: an earlier start's.
    // Anywhere else the caller is where it stands (a branch by its full ref, since --short can
    // print an ambiguous heads/<name>).
    let orig = marked(top)
        .or_else(|| {
            git(top, &["symbolic-ref", "-q", "HEAD"])
                .map(|r| r.strip_prefix("refs/heads/").unwrap_or(&r).to_string())
        })
        .or_else(|| git(top, &["rev-parse", "HEAD"]))?;
    let sha = git(top, &["rev-parse", commit]).unwrap_or_default();
    if fs::write(&mk, format!("{orig}\t{sha}\n")).is_err() {
        say(&format!(
            "canary start: could not record {orig} in {}",
            mk.display()
        ));
        return None;
    }
    Some((mk, orig))
}

/// The files and directories the tree ignores now.
fn ignored(top: &Path) -> Vec<String> {
    let args = [
        "ls-files",
        "-z",
        "--others",
        "--ignored",
        "--exclude-standard",
        "--directory",
    ];
    git(top, &args)
        .unwrap_or_default()
        .split('\0')
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect()
}

/// After the checkout: a base that leaves a tracked path untracked puts the tree back (2, or 1 when
/// it cannot), then tests/vendor is linked in (1 when it cannot be); 0 when the tree is ready.
fn arrive(top: &Path, base: &str, from: &str, orig: &str, ign: &[String]) -> i32 {
    let td = top.display();
    let mut left = left_of(top, from);
    if !left.is_empty() && !ign.is_empty() && clear_ignored(top, &left, ign) {
        left = left_of(top, from);
    }
    if !left.is_empty() {
        let left = left.join(" ");
        if !restore(top, orig) {
            say(&format!("canary start: {base} leaves {left} untracked in {td}, and {td} could not be put back at {orig}"));
            return 1;
        }
        say(&format!("canary start: {base} leaves {left} untracked in {td} (git could not remove a tracked directory that is not empty: a submodule's copy, or a repo in its ignored files), so {td} stays at {orig}"));
        return 2;
    }
    // Here, outside the lane sandbox, so the run can run the tests its brief names.
    if let Err(e) = vendor(top, base) {
        eprintln!("{e}");
        if !restore(top, orig) {
            say(&format!(
                "canary start: {td} could not be put back at {orig}"
            ));
        }
        say(&format!(
            "canary start: could not link {td}/tests/vendor, so the run would have no bats"
        ));
        return 1;
    }
    0
}

/// canary_keep: the run's own diff from base saved to `patch` before the oracle is laid over the
/// tree; false, said, when the tree is to stay as the run left it. Score resets only a linked
/// worktree detached at a start: in a main checkout, or on a branch, the reset would discard real work.
fn keep(tree: &Path, base: &str, patch: &Path) -> bool {
    let td = tree.display();
    if !agent_core::forge::remote::is_linked_checkout(&tree.to_string_lossy()) {
        say(&format!(
            "canary score: {td} is no linked worktree, so it stays as the run left it"
        ));
        return false;
    }
    if git_ok(tree, &["symbolic-ref", "-q", "HEAD"], None) {
        say(&format!("canary score: {td} is on a branch, not detached by canary start, so it stays as the run left it"));
        return false;
    }
    // Staged only to diff the untracked files too, then unstaged, so the oracle runs on the tree as it was.
    let diff = || {
        let out = File::create(patch).ok()?;
        fleet_base::status(
            Command::new("git")
                .arg("-C")
                .arg(tree)
                .args([
                    "diff",
                    "--cached",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--src-prefix=a/",
                    "--dst-prefix=b/",
                    base,
                ])
                .stdin(Stdio::null())
                .stdout(out),
        )
        .ok()
        .filter(|s| s.success())
    };
    let ok =
        git_status(tree, &["add", "-A"]) && diff().is_some() && git_status(tree, &["reset", "-q"]);
    if !ok {
        say(&format!(
            "canary score: could not save the run's diff, so {td} stays as the run left it"
        ));
    }
    ok
}

/// The run-types file dispatch reads: DISPATCH_RUN_TYPES, else this checkout's.
fn run_types_path() -> PathBuf {
    if let Some(p) = Some(super::var("DISPATCH_RUN_TYPES")).filter(|p| !p.is_empty()) {
        return p.into();
    }
    fleet_base::checkout::own_path()
        .ok()
        .and_then(|exe| crate::front::bash_dir(&exe, "fleet-bench").ok())
        .and_then(|d| d.ancestors().nth(3).map(Path::to_path_buf))
        .unwrap_or_else(agent_core::session::home)
        .join(".config/fleet-dispatch/run-types.json")
}

/// Whether `end` (none: "none") is one of the
/// outside_ends of the run type fleet-bench judges: an end outside the model.
fn outside_end(end: &str) -> Result<bool, String> {
    let f = run_types_path();
    let doc = fs::read_to_string(&f)
        .ok()
        .and_then(|t| json::parse(&t))
        .ok_or_else(|| format!("run-types: {} is unreadable", f.display()))?;
    let Value::Obj(types) = doc.at("run_types") else {
        return Err(format!("run-types: {} has no run_types", f.display()));
    };
    let (_, rt) = types
        .iter()
        .find(|(_, t)| t.at("judged_by").as_str() == Some("fleet-bench"))
        .ok_or("run-types: no run type is judged by 'fleet-bench'")?;
    let end = if end.is_empty() { "none" } else { end };
    Ok(strs(rt.at("outside_ends")).iter().any(|e| e == end))
}

/// The config a run ran under: each repo's name and HEAD, by BENCH_CANARY_CONFIG_REPOS.
fn config(repos: &str) -> Value {
    let mut cfg: Vec<(String, Value)> = Vec::new();
    for r in repos.split(':') {
        let name = Path::new(r)
            .file_name()
            .map_or(r.to_string(), |n| n.to_string_lossy().into_owned());
        let head = git(Path::new(r), &["rev-parse", "--short=12", "HEAD"])
            .unwrap_or_else(|| "null".into());
        cfg.retain(|(k, _)| *k != name);
        cfg.push((name, Value::Str(head)));
    }
    Value::Obj(cfg)
}

/// canary score <id>: the oracle run over the session's tree and one score row appended, then the
/// tree put back where start found it, clean, so wt reaps it as landed; the run's diff stays as
/// `<run>.patch` beside its log. A run is the queue item or the task and week, and scores once
/// (a second score is refused unless the first was not run). The item's end_reason says why the
/// session ended; an end in the run type's outside_ends scores pass null, not run. An oracle it
/// cannot lay or run (rc 98) reads instrument; a positive control run is marked control.
pub(super) fn score(env: &Env, args: &[String]) -> i32 {
    let usage = || {
        say("usage: fleet-bench canary score <id>");
        2
    };
    let [id] = args else { return usage() };
    if id.is_empty() {
        return usage();
    }
    let Some(t) = task(env, id) else { return 2 };
    let Some(top) = toplevel() else {
        say("canary score: not in a git worktree");
        return 2;
    };
    let td = top.display();
    // A run is the queue item, else the task and week.
    let run = match env.item.as_str() {
        "" => format!("canary-{id}-{}", env.week()),
        it => it.to_string(),
    };
    let lane = lane(env);
    if let Err(rc) = may_score(env, &run, &lane) {
        return rc;
    }
    let (dir, log) = run_log(env, &run);
    let ld = log.display();
    harness_log(env, &dir, &run, &log);
    let base = s(t.at("base")).to_string();
    let reset = keep(&top, &base, &dir.join(format!("{run}.patch")));
    // A tree it resets is its own to relink; one it leaves as the run left it keeps its own tests/vendor.
    if reset {
        if let Err(e) = vendor(&top, &base) {
            note(&log, &e);
            say(&format!(
                "canary score: could not link {td}/tests/vendor (log {ld})"
            ));
            return 1;
        }
    }
    let rc = oracle(env, &t, &top, &log);
    let end = s(lane.at("end_reason")).to_string();
    let Some((pass, verdict)) = verdict_of(env, rc, &end, (&top, &log)) else {
        return 1;
    };
    let row = score_row(env, &t, &lane, &run, (&pass, rc, &end));
    if agent_core::files::append(&env.canary, &(row.to_json() + "\n")).is_err() {
        say(&format!(
            "canary score: could not record {run} in {}",
            env.canary.display()
        ));
        return 1;
    }
    println!("canary {id}: {verdict} (exit {rc}), log {ld}");
    if row.at("control").truthy() && pass == Value::Bool(false) {
        let batch = kpi::canary_batch(&row);
        say(&format!("canary score: the positive control failed, so every run of {batch} reads instrument, in no rate (fix the oracle or the sandbox, then rerun)"));
    }
    put_back(&top, &base, reset);
    0
}

/// A run scores once (a second score is refused, 3, unless the first was not run), and a queue
/// item's run names its model: a row without one says nothing about what ran, so the tree is left
/// as the run made it until the item has one (1).
fn may_score(env: &Env, run: &str, lane: &Value) -> Result<(), i32> {
    let scores = env.scores().unwrap_or_default();
    if scores
        .iter()
        .any(|r| r.at("run").as_str() == Some(run) && !matches!(r.at("pass"), Value::Null))
    {
        say(&format!("canary score: {run} is already scored"));
        return Err(3);
    }
    if !env.item.is_empty() && s(lane.at("model")).is_empty() {
        let it = &env.item;
        say(&format!("canary score: {run} records no model (queue item {it} has none, and dispatch's start sets it), so the row would not say what ran: agent-queue set {it} model=<model>, then score again"));
        return Err(1);
    }
    Ok(())
}

/// The run's directory and its log there, emptied.
fn run_log(env: &Env, run: &str) -> (PathBuf, PathBuf) {
    let dir = env.dir.join("canary");
    let _ = fs::create_dir_all(&dir);
    let log = dir.join(format!("{run}.log"));
    let _ = File::create(&log);
    (dir, log)
}

/// The harness's own log of the run, kept before its shared log rotates it away.
fn harness_log(env: &Env, dir: &Path, run: &str, log: &Path) {
    if env.run_log.is_empty() {
        return;
    }
    let hl = dir.join(format!("{run}.harness.log"));
    let rc = match (File::create(&hl), append_to(log)) {
        (Ok(out), Ok(err)) => code(fleet_base::status(
            Command::new("timeout")
                .args([&env.timeout, "bash", "-c", &env.run_log])
                .stdin(Stdio::null())
                .stdout(out)
                .stderr(err),
        )),
        _ => 1,
    };
    if rc != 0 {
        note(
            log,
            &format!("canary score: the harness log command exited {rc}"),
        );
    }
    if fs::metadata(&hl).map_or(true, |m| m.len() == 0) {
        let _ = fs::remove_file(&hl);
    }
}

/// The oracle's exit read as pass and verdict, each doubt said: an end outside the model is not
/// run, and an oracle it could not lay or run (98) is instrument; none, said, when the run type's
/// ends cannot be read.
fn verdict_of(
    env: &Env,
    rc: i32,
    end: &str,
    (top, log): (&Path, &Path),
) -> Option<(Value, String)> {
    if !env.item.is_empty() && end.is_empty() {
        say("canary score: the session's end is unknown (the item has no end_reason: the harness record said nothing), so the oracle alone scores it");
    }
    let outside = outside_end(end).map_err(|e| say(&e)).ok()?;
    if rc == 98 {
        let (td, ld) = (top.display(), log.display());
        say(&format!("canary score: the oracle could not be laid over {td}, or its script or runner was not found, so the run reads instrument (log {ld})"));
    }
    Some(match rc {
        98 => (Value::Null, "instrument".into()),
        _ if outside => (Value::Null, format!("not run (the session ended: {end})")),
        0 => (Value::Bool(true), "pass".to_string()),
        _ => (Value::Bool(false), "fail".to_string()),
    })
}

/// The score row; a positive control run (an opus base lane on a 1-point task with no merge) is
/// marked control.
fn score_row(
    env: &Env,
    t: &Value,
    lane: &Value,
    run: &str,
    (pass, rc, end): (&Value, i32, &str),
) -> Value {
    let control = kpi::canary_base(lane)
        && lane.at("model").as_str() == Some("opus")
        && t.at("pts").as_f64() == Some(1.0)
        && matches!(t.at("merge"), Value::Null);
    let mut row = Value::obj(vec![
        ("epoch", Value::Num(env.now as f64)),
        ("run", Value::Str(run.into())),
        ("id", t.at("id").clone()),
        ("project", t.at("project").clone()),
        ("pr", t.at("pr").clone()),
        ("session_id", lane.at("session_id").clone()),
        ("harness", lane.at("harness").clone()),
        ("model", lane.at("model").clone()),
        ("effort", lane.at("effort").clone()),
        ("pass", pass.clone()),
        ("rc", Value::Num(f64::from(rc))),
        (
            "end_reason",
            if end.is_empty() {
                Value::Null
            } else {
                Value::Str(end.into())
            },
        ),
        ("config", config(&env.config_repos)),
    ]);
    let text = transcript(lane);
    row.put("opened", opened(text.as_deref()));
    row.put("cc_version", cc_version(text.as_deref()));
    if lane.at("context").truthy() {
        row.put("context", lane.at("context").clone());
    }
    if control {
        row.put("control", Value::Bool(true));
    }
    row
}

/// The score is recorded, so a tree left dirty is said, not failed: the run's item still closes. A
/// tree keep reset goes back to base, clean, then where start found it.
fn put_back(top: &Path, base: &str, reset: bool) {
    let td = top.display();
    if !reset {
        if let Some(orig) = marked(top) {
            say(&format!("canary score: canary start found {td} at {orig}, and it stays where the run left it{}", kept_note(top)));
        }
        return;
    }
    if !(git_status(top, &["reset", "-q", "--hard", base]) && git_status(top, &["clean", "-fdq"])) {
        say(&format!(
            "canary score: could not put {td} back at {}, so wt reap leaves it",
            short(base)
        ));
        return;
    }
    // A repo the run made (its own .git directory) goes too; a submodule's copy (.git a file) stays,
    // since what it holds is in no patch (ar-5933).
    for p in untracked(top) {
        if p.ends_with('/') && top.join(format!("{p}.git")).is_dir() {
            let _ = fs::remove_dir_all(top.join(&p));
        }
    }
    // Then back where start found it, so a session's tree is on its branch again (ar-5935).
    if let Some(orig) = marked(top) {
        if !restore(top, &orig) {
            say(&format!(
                "canary score: could not put {td} back on {orig}, so it stays at {}",
                short(base)
            ));
        }
    }
    let dirty = git(
        top,
        &["-c", "core.quotePath=false", "status", "--porcelain"],
    )
    .unwrap_or_default();
    if !dirty.is_empty() {
        let paths: Vec<&str> = dirty.lines().map(|l| l.get(3..).unwrap_or("")).collect();
        say(&format!(
            "canary score: {td} keeps {} after its reset, so wt reap leaves it",
            paths.join(" ")
        ));
    }
}

/// canary verify [id...]: each oracle must fail at base and pass at merge (with its known answer
/// for a task with no merge), in a throwaway worktree of the project's checkout; 1 when any does not.
pub(super) fn verify(env: &Env, ids: &[String]) -> i32 {
    let tasks = match env.tasks(ids) {
        Ok(t) => t,
        Err(e) => {
            say(&e);
            return 2;
        }
    };
    if tasks.is_empty() {
        say("canary: no tasks");
        return 2;
    }
    let mut bad = 0;
    for t in &tasks {
        let (line, ok) = verify_task(env, t);
        println!("{line}");
        if !ok {
            bad = 1;
        }
    }
    bad
}

/// canary_verify_task: `ok <id>: ...` when its oracle fails at base and passes at merge (or with its
/// answer), else `BAD <id>: ...`; verify runs it per task, harvest on a task before it keeps it.
pub(super) fn verify_task(env: &Env, t: &Value) -> (String, bool) {
    let root = match super::var("XDG_CACHE_HOME") {
        c if !c.is_empty() => PathBuf::from(c),
        _ => agent_core::session::home().join(".cache"),
    }
    .join("fleet-bench/canary-verify");
    let _ = fs::create_dir_all(&root);
    let id = s(t.at("id"));
    let project = s(t.at("project"));
    let Some(repo) = env.repo_mapped(project).or_else(toplevel) else {
        return (format!("BAD {id}: no checkout of {project}"), false);
    };
    let (tmp, log) = (root.join(id), root.join(format!("{id}.log")));
    let _ = File::create(&log);
    let tmps = tmp.to_string_lossy();
    git_ok(&repo, &["worktree", "remove", "--force", &tmps], None);
    let _ = fs::remove_dir_all(&tmp);
    let base = s(t.at("base"));
    if !git_ok(
        &repo,
        &["worktree", "add", "-q", "--detach", &tmps, base],
        Some(&log),
    ) {
        return (format!("BAD {id}: no worktree at base"), false);
    }
    if let Err(e) = vendor(&tmp, base) {
        note(&log, &e);
        return (format!("BAD {id}: could not link tests/vendor"), false);
    }
    let b = oracle(env, t, &tmp, &log);
    let m = match answer(env, t, &tmp, &log) {
        0 => oracle(env, t, &tmp, &log),
        rc => rc,
    };
    git_status(&repo, &["worktree", "remove", "--force", &tmps]);
    let after = if s(t.at("merge")).is_empty() {
        "answer"
    } else {
        "merge"
    };
    if b != 0 && b != 98 && m == 0 {
        (format!("ok {id}: base exit {b}, {after} passes"), true)
    } else {
        (
            format!(
                "BAD {id}: base exit {b}, {after} exit {m} (log {})",
                log.display()
            ),
            false,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bash_line_names_each_md_path_it_holds() {
        assert_eq!(
            md_paths("cat docs/a.md && rg x b.md.bak c.md/d.md"),
            ["docs/a.md", "c.md/d.md"]
        );
        assert_eq!(
            md_paths("less \"x/y.md\" 'z.mdx' p=q.md"),
            ["x/y.md", "q.md"]
        );
        assert!(md_paths("echo none").is_empty());
    }

    #[test]
    fn a_transcript_opens_reads_skills_and_bash_paths_but_no_glob() {
        let line = |name: &str, input: &str| {
            format!(
                r#"{{"type":"assistant","message":{{"content":[{{"type":"tool_use","name":"{name}","input":{input}}}]}}}}"#
            )
        };
        let text = [
            line("Read", r#"{"file_path":"/r/CLAUDE.md"}"#),
            line("Read", r#"{"file_path":"/r/x.rs"}"#),
            line("Skill", r#"{"skill":"go"}"#),
            line("Skill", r#"{}"#),
            line("Bash", r#"{"command":"cat a.md docs/*.md"}"#),
            r#"{"type":"user","message":{"content":[{"type":"tool_use","name":"Read","input":{"file_path":"u.md"}}]}}"#.into(),
            "not json".into(),
        ]
        .join("\n");
        let mut got = opened_in(&text);
        got.sort();
        assert_eq!(got, ["/r/CLAUDE.md", "a.md", "skill:?", "skill:go"]);
    }

    #[test]
    fn the_version_is_the_main_threads_last_answer() {
        let text = [
            r#"{"type":"assistant","version":"2.1.356"}"#,
            r#"{"type":"assistant","version":"2.1.357"}"#,
            r#"{"type":"user","version":"3.0.0"}"#,
            r#"{"type":"assistant","isSidechain":true,"version":"3.0.1"}"#,
            "not json",
        ]
        .join("\n");
        assert_eq!(cc_version(Some(&text)), Value::Str("2.1.357".into()));
        assert_eq!(cc_version(Some(r#"{"type":"assistant"}"#)), Value::Null);
        assert_eq!(cc_version(None), Value::Null);
    }
}
