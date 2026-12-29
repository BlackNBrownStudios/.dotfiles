//! `settings promote KEY [--dry-run]`: a PR in each repo that holds KEY's default, making its standing
//! override the default; `settings end KEY` runs once the last merges (its After deploy line). The
//! file edits are agent-core's ([`agent_core::settings::promote`]); this plans them, checks each on a
//! scratch copy, and cuts, pushes and opens each repo's branch.

use super::{die, Cx, Done, Stop};
use crate::json::{self, Value};
use agent_core::forge::remote::{forge_remote, state_dir, Hosts, NotForgejo};
use agent_core::settings::{promote::edit, Settings};
use std::path::{Path, PathBuf};
use std::process::Command;

/// One file edit: its op, its arg, the checkout it is in and its path there.
struct Edit {
    op: String,
    arg: String,
    top: String,
    rel: String,
}

/// One repo a promote opens a PR in: the remote it pushes to, its Forgejo name (empty on GitHub),
/// and the branch it cuts from.
struct Repo {
    top: String,
    remote: String,
    fj: String,
    base: String,
}

struct Promote<'a> {
    key: &'a str,
    val: String,
    cur: String,
    ty: String,
    branch: String,
    title: String,
    slug: String,
    opened: Vec<String>,
}

/// The value of `key`'s last standing override among the `live` rows, "" when it has none.
fn standing(live: &str, key: &str) -> String {
    live.lines()
        .rev()
        .map(|l| l.split('|').collect::<Vec<_>>())
        .filter(|f| f.first() == Some(&key) && f.get(3).is_some_and(|u| u.is_empty()))
        .find_map(|f| f.get(1).map(|v| v.to_string()))
        .unwrap_or_default()
}

pub(super) fn run(cx: &Cx, args: &[&str]) -> Done {
    let (key, dry) = match args {
        [k] => (*k, false),
        [k, "--dry-run"] => (*k, true),
        _ => return Err(Stop::Usage),
    };
    let s = cx.known(key)?;
    // a promote makes an override the default, so who may set the key may promote it; not logged as a
    // refused set or end, which it is not
    if let Some(why) = s.refusal(key, &Cx::actor()) {
        return die(why);
    }
    let val = standing(&cx.live(), key);
    if val.is_empty() {
        return die(format!("{key} has no standing override to promote (a window ends by itself; settings set {key} <value> lays one)"));
    }
    let cur = s.default_text(key).trim_end_matches('\n').to_string();
    if val == cur {
        return die(format!(
            "{key}'s override is already its default ({cur}): settings end {key} drops it"
        ));
    }
    let mut p = Promote::new(key, val, cur, s.meta(key, "type").unwrap_or_default());
    let edits = p.check(&plan(cx, &s, key)?)?;
    let mut tops: Vec<String> = Vec::new();
    for e in &edits {
        if !tops.contains(&e.top) {
            tops.push(e.top.clone());
        }
    }
    let repos = tops
        .iter()
        .map(|t| p.forge(t, dry))
        .collect::<Result<Vec<_>, _>>()?;
    if dry {
        p.dry_run(&edits, &repos);
        return Ok(0);
    }
    for (i, r) in repos.iter().enumerate() {
        let next = repos.get(i + 1).map(|n| n.top.as_str());
        let url = p.open(r, next, &edits)?;
        p.opened.push(url);
    }
    println!(
        "{key}: {} is the default in {} PR(s), {}; settings end {key} runs when the last merges (its After deploy line)",
        p.val,
        repos.len(),
        p.opened.join(" ")
    );
    Ok(0)
}

/// Each `op|arg|file` the promote of KEY edits: its conf line, or its registry row (and the test
/// fixture that mirrors the registry) plus the line a conf group reads.
fn plan(cx: &Cx, s: &Settings, key: &str) -> Result<Vec<(String, String, String)>, Stop> {
    let conf = s.meta(key, "conf").unwrap_or_default();
    let file = || s.conf_file(key).unwrap_or_default();
    if !conf.is_empty() {
        let op = match s.conf_meta(&conf, "form").unwrap_or_default().as_str() {
            "json" => "json",
            "yaml" => return die(format!("{key}'s default is a value in {}, a yaml conf, which promote does not write yet: change it there by PR, then settings end {key}", file())),
            "opts" => return die(format!("{key}'s default is a token on a line of {}, which promote does not write yet: change it there by PR, then settings end {key}", file())),
            _ => {
                let name = s.conf_name(key);
                let has_line = std::fs::read_to_string(file())
                    .is_ok_and(|t| t.lines().any(|l| l.starts_with(&format!("{name}="))));
                if s.has_row(key) || has_line { "line" } else { "line+" }
            }
        };
        return Ok(vec![(op.into(), s.conf_name(key), file())]);
    }
    let grp = key.split('.').next().unwrap_or(key);
    let (mut op, mut arg) = ("default", String::new());
    if !s.conf_meta(grp, "dir").unwrap_or_default().is_empty() {
        let form = s.conf_meta(grp, "form").unwrap_or_default();
        if !form.is_empty() {
            return die(format!("{key} has no value in the {grp} {form} conf to change: add it there by PR, then settings end {key}"));
        }
        (op, arg) = ("conf", grp.to_string());
    }
    let reg_path = &cx.paths.registry;
    let reg = std::fs::canonicalize(reg_path).unwrap_or_else(|_| reg_path.clone());
    let fix = cx.paths.repo.join("tests/fixtures/settings/settings.json");
    let mut out = Vec::new();
    if fix.exists() && std::fs::canonicalize(&fix).ok().as_ref() != Some(&reg) {
        if std::fs::read(&fix).ok() != std::fs::read(&reg).ok() {
            return die(format!("{} is not {} byte for byte, so a promote would carry their drift: bring them in step first (settings_registry.bats)", fix.display(), reg.display()));
        }
        out.push((op.to_string(), arg.clone(), fix.display().to_string()));
    }
    out.push((op.to_string(), arg.clone(), reg.display().to_string()));
    if op == "conf" {
        out.push(("line+".into(), s.conf_key(grp, key), s.conf_path(grp, key)));
    }
    Ok(out)
}

fn git(dir: &Path) -> Command {
    let mut c = Command::new("git");
    c.arg("-C").arg(dir);
    c
}

/// A git command run with its output shown, as bash's plain call; true when it exits 0.
fn ok(cmd: &mut Command) -> bool {
    crate::status(cmd).is_ok_and(|s| s.success())
}

impl<'a> Promote<'a> {
    fn new(key: &'a str, val: String, cur: String, ty: String) -> Self {
        let slug: String = key
            .chars()
            .map(|c| match c {
                '.' | '_' => '-',
                c => c.to_ascii_lowercase(),
            })
            .collect();
        Promote {
            key,
            title: format!("feat(settings): {key} {val}, was {cur} (settings promote)"),
            branch: format!("settings-promote-{slug}"),
            ty,
            val,
            cur,
            slug,
            opened: Vec::new(),
        }
    }

    /// Each planned edit made on a scratch copy first, so a file promote cannot change fails before
    /// anything is cut.
    fn check(&self, plan: &[(String, String, String)]) -> Result<Vec<Edit>, Stop> {
        let key = self.key;
        let mut out = Vec::new();
        for (op, arg, file) in plan {
            let f = std::fs::canonicalize(file).unwrap_or_else(|_| PathBuf::from(file));
            if !f.is_file() {
                return die(format!("{key}'s default is in {file}, which is not there"));
            }
            let dir = f.parent().unwrap_or(Path::new("/"));
            let (rc, top) = crate::code_and_out(git(dir).args(["rev-parse", "--show-toplevel"]));
            let top = top.trim().to_string();
            if rc != 0 || top.is_empty() {
                return die(format!("{file} is not in a git checkout, so there is no PR to cut: change its default there by hand, then settings end {key}"));
            }
            let rel = f
                .strip_prefix(&top)
                .map_or_else(|_| f.display().to_string(), |r| r.display().to_string());
            let tmp = std::env::temp_dir().join(format!(
                "settings-promote.{}.{}",
                std::process::id(),
                out.len()
            ));
            let r = std::fs::copy(&f, &tmp)
                .map_err(|e| format!("cannot copy it: {e}"))
                .and_then(|_| edit(&tmp, op, arg, key, &self.val, &self.ty));
            let _ = std::fs::remove_file(&tmp);
            if let Err(r) = r {
                return die(format!("cannot promote {key} in {rel}: {r}"));
            }
            out.push(Edit {
                op: op.clone(),
                arg: arg.clone(),
                top,
                rel,
            });
        }
        Ok(out)
    }

    /// The worktree the promote's branch of TOP is cut in.
    fn wt(&self, top: &str) -> PathBuf {
        let root = std::env::var("SETTINGS_WORKTREES")
            .ok()
            .filter(|v| !v.is_empty())
            .map_or_else(
                || agent_core::session::home().join(".worktrees"),
                PathBuf::from,
            );
        let name = base_name(top);
        root.join(format!(
            "{}-promote-{}",
            name.trim_start_matches('.'),
            self.slug
        ))
    }

    /// TOP's remote, Forgejo name and base, read before anything is cut (a dry run too, so it fails
    /// where the real one would): a Forgejo repo is its listed remote, its token read unless DRY; a
    /// GitHub one is origin.
    fn forge(&self, top: &str, dry: bool) -> Result<Repo, Stop> {
        let (remote, fj) = match forge_remote(top, &Hosts::from_env(), &state_dir()) {
            Ok((remote, fj)) => {
                if !dry {
                    crate::forge::client_for(&fj, "").map_err(|f| Stop::Die(f.err.trim_end().to_string()))?;
                }
                (remote, fj)
            }
            Err(NotForgejo::GitHub) => ("origin".to_string(), String::new()),
            Err(NotForgejo::Unlisted) => {
                return die(format!("{top} is Forgejo-canonical, but none of its remotes is on a host SO_FORGEJO_HOSTS lists"))
            }
        };
        let base = agent_core::merge_proof::merge_proof_ref(
            top,
            &remote,
            &agent_core::merge_proof::env_branch(),
        )
        .ok_or_else(|| Stop::Die(format!("cannot tell {top}'s default branch")))?;
        let wt = self.wt(top);
        if wt.exists() {
            return die(format!(
                "{} is already there: an earlier promote of {} is open (merge or reap it)",
                wt.display(),
                self.key
            ));
        }
        Ok(Repo {
            top: top.to_string(),
            remote,
            fj,
            base,
        })
    }

    fn dry_run(&self, edits: &[Edit], repos: &[Repo]) {
        let (key, val, cur) = (self.key, &self.val, &self.cur);
        for e in edits {
            let (rel, arg) = (&e.rel, &e.arg);
            match e.op.as_str() {
                "line" => println!("{rel}: {arg}={cur} -> {arg}={val}"),
                "line+" => {
                    println!("{rel}: adds {arg}={val} (the line its readers fell back from, {cur})")
                }
                "json" => println!("{rel}: .{arg} {cur} -> {val}"),
                "default" => println!("{rel}: {key} default {cur} -> {val}"),
                _ => println!("{rel}: {key} default {cur} -> conf {arg}"),
            }
        }
        for r in repos {
            println!("PR in {}: {}", base_name(&r.top), self.title);
        }
        println!("after it merges: settings end {key}");
    }

    /// The failure, naming the PRs already open.
    fn fail<T>(&self, msg: String) -> Result<T, Stop> {
        if self.opened.is_empty() {
            die(msg)
        } else {
            die(format!("{msg} (already open: {})", self.opened.join(" ")))
        }
    }

    /// TOP's promote branch and worktree removed, so a retry starts clean; then the failure.
    fn undo<T>(&self, top: &Path, wt: &Path, msg: String) -> Result<T, Stop> {
        let _ = crate::output(git(top).args(["worktree", "remove", "--force"]).arg(wt));
        let _ = crate::output(git(top).args(["branch", "-D", &self.branch]));
        self.fail(msg)
    }

    /// The PR body of one repo; NEXT is the repo whose PR comes after it, None for the last, which
    /// alone ends the override once merged.
    fn body(&self, next: Option<&str>) -> String {
        let (key, val) = (self.key, &self.val);
        let mut b = format!("settings promote: {key} has been {val} as a standing override, and its default is {}. This makes {val} the default.", self.cur);
        match next {
            Some(n) => b.push_str(&format!("\n\nThe other half is the branch {} of {}, whose PR changes the file its readers read. Land this one first: that repo's CI compares its registry with this repo's main (tests/unit/settings_registry.bats).", self.branch, base_name(n))),
            None => {
                if !self.opened.is_empty() {
                    b.push_str(&format!("\n\nIt lands after {}, the half its CI compares with.", self.opened.join(" ")));
                }
                b.push_str(&format!("\n\nAfter deploy: settings end {key}"));
            }
        }
        b
    }

    /// The URL of TOP's PR: a branch cut from its trunk in its own worktree, its edits, a commit, a
    /// push, and the PR (the Forgejo API for a Forgejo repo, else gh).
    fn open(&self, r: &Repo, next: Option<&str>, edits: &[Edit]) -> Result<String, Stop> {
        let (key, branch, base) = (self.key, &self.branch, &r.base);
        let top = Path::new(&r.top);
        let wt = self.wt(&r.top);
        let trunk = base.split_once('/').map_or(base.as_str(), |(_, b)| b);
        if !ok(git(top).args(["fetch", "-q", &r.remote, trunk])) {
            return self.fail(format!("cannot fetch {base}"));
        }
        if !ok(git(top)
            .args(["worktree", "add", "-q", "-b", branch])
            .arg(&wt)
            .arg(base))
        {
            return self.fail(format!("cannot cut {branch} from {base} in {} (a branch of that name is left from an earlier promote: delete it)", r.top));
        }
        for e in edits.iter().filter(|e| e.top == r.top) {
            if let Err(why) = edit(&wt.join(&e.rel), &e.op, &e.arg, key, &self.val, &self.ty) {
                return self.undo(
                    top,
                    &wt,
                    format!("cannot promote {key} in {} at {base}: {why}", e.rel),
                );
            }
            ok(git(&wt).args(["add", "--", &e.rel]));
        }
        if !ok(git(&wt).args(["commit", "-q", "-m", &self.title])) {
            return self.undo(
                top,
                &wt,
                format!(
                    "nothing to commit: {base} already has {key} at {}",
                    self.val
                ),
            );
        }
        if !ok(git(&wt).args(["push", "-q", "-u", &r.remote, branch])) {
            return self.undo(
                top,
                &wt,
                format!(
                    "cannot push {branch} to {}: nothing was opened in {}, run it again",
                    r.remote, r.top
                ),
            );
        }
        let body = self.body(next);
        if !r.fj.is_empty() {
            forgejo_pr(&r.fj, [&self.title, &body, branch, trunk]).or_else(|why| {
                self.fail(format!("cannot open the PR on {} ({why}): {branch} is pushed from {}; open it with the forgejo-ops Pull requests recipe", r.fj, wt.display()))
            })
        } else {
            gh_pr(&wt, &self.title, &body).or_else(|_| {
                self.fail(format!("cannot open the PR: {branch} is pushed from {}; open it by hand with gh pr create there", wt.display()))
            })
        }
    }
}

/// Open a PR with gh from the worktree `wt`: its URL, or Err when gh printed none.
fn gh_pr(wt: &Path, title: &str, body: &str) -> Result<String, ()> {
    let (rc, url) = crate::code_and_out(
        Command::new("gh")
            .current_dir(wt)
            .args(["pr", "create", "--title", title, "--body", body]),
    );
    let url = url.trim();
    if rc != 0 || url.is_empty() {
        return Err(());
    }
    Ok(url.to_string())
}

/// Open a PR on the Forgejo repo `fj`: its URL, or why it was not opened.
fn forgejo_pr(fj: &str, [title, body, head, base]: [&str; 4]) -> Result<String, String> {
    let data = Value::obj(vec![
        ("title", json::text(title)),
        ("body", json::text(body)),
        ("head", json::text(head)),
        ("base", json::text(base)),
    ])
    .to_json();
    let post = [
        "-X",
        "POST",
        "-H",
        "Content-Type: application/json",
        "--data-binary",
        &data,
    ]
    .map(String::from);
    let (rc, raw) = match crate::forge::client_for(fj, "").map(|mut c| c.get(fj, "pulls", &post)) {
        Ok(rep) => (rep.rc, String::from_utf8_lossy(&rep.body).into_owned()),
        Err(f) => (f.rc.max(1), f.err),
    };
    let v = json::parse(&raw).unwrap_or_default();
    match v.at("html_url").as_str() {
        Some(url) if rc == 0 && !url.is_empty() => Ok(url.to_string()),
        _ => Err(v
            .at("message")
            .as_str()
            .map_or(raw.trim().to_string(), str::to_string)),
    }
}

/// A path's last part, as basename prints it.
fn base_name(p: &str) -> String {
    Path::new(p)
        .file_name()
        .map_or_else(|| p.to_string(), |n| n.to_string_lossy().into_owned())
}
