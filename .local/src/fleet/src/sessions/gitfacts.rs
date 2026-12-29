//! The git facts a session's row reads (once lib/facts.sh `git_facts` and what it calls): HEAD's PR out
//! of the pass's PR store (`pr_of_head`, `pr_for_head`, `pr_holding_head`), how far the branch is
//! behind its base (`sync_facts`), the dirty names a reason lists (`dirty_names`), whether a HEAD
//! past its merged PR is nothing new (`merged_inpr`), a worker's checkout read from the row it
//! pushed (`worker_git_facts`, `worker_clone`), and the dotfiles checkouts off their default branch
//! (`off_default_checkouts`).
//!
//! The dirty paths and the unlanded-file count stay in `fleet-worker-panel.sh` (`dirty_paths`,
//! `unlanded_files`): that text is also run on each fleet worker, so it cannot become Rust-only
//! without a second definition. One bridge per row reads both (`checkout_reads`). The
//! superproject's base, which `unlanded_files` reads for a submodule, is computed here (`pass_base`:
//! this pass's fetch, then the default base) and handed over, so the lib's own reader is not needed.

use super::git::{self, git_ok, NO_LAZY_FETCH};
use super::pass::Pass;
use super::prs;
use super::runs::{self, OpenCi};
use crate::field;
use crate::json::{self, Value};
use agent_core::cmd::stdout_of;
use agent_core::files::nonempty;
use agent_core::forge::remote::url_repo;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};

/// `${s#*/}`: `s` without its first path part, as a default base `origin/main` is read as `main`.
pub(super) fn after_slash(s: &str) -> &str {
    s.split_once('/').map_or(s, |(_, rest)| rest)
}

pub(super) fn git_out(dir: &str, args: &[&str]) -> Option<String> {
    stdout_of(Command::new("git").arg("-C").arg(dir).args(args))
}

/// `dir` has the commit `sha` (once facts.sh has_commit), without a lazy fetch of a missing one.
pub fn has_commit(dir: &str, sha: &str) -> bool {
    git::git_ok_env(
        dir,
        &["cat-file", "-e", &format!("{sha}^{{commit}}")],
        NO_LAZY_FETCH,
    )
}

fn is_ancestor(dir: &str, a: &str, b: &str) -> bool {
    prs::is_ancestor(dir, a, b)
}

/// `dir`'s default base after this pass's fetch of it: the base reader a pass hands `unlanded_files`.
fn pass_base(p: &Pass, dir: &str) -> String {
    git::tick_fetch(dir, p.cache);
    git::default_base(dir, &p.base())
        .trim_end_matches('\n')
        .to_string()
}

/// A dirty-file reason names this many paths, then "+N more".
const DIRTY_NAMES: usize = 3; // mechanism: a reason stays one readable line

/// The first `DIRTY_NAMES` of `paths` (one per line, blanks skipped) for a reason, "+N more" past that, `-`
/// for none. "1 dirty file(s)" alone sent agent-18 (2026-11-04) and the human guessing: the one
/// file was a submodule Unity had re-imported.
pub fn dirty_names(paths: &str) -> String {
    let mut n = 0usize;
    let mut s = String::new();
    for l in paths
        .split('\n')
        .filter(|l| l.chars().any(|c| c != ' ' && c != '\t'))
    {
        n += 1;
        if n <= DIRTY_NAMES {
            if n > 1 {
                s.push_str(", ");
            }
            s.push_str(l);
        }
    }
    if n > DIRTY_NAMES {
        s.push_str(&format!(", +{} more", n - DIRTY_NAMES));
    }
    if n == 0 {
        "-".into()
    } else {
        s
    }
}

/// A HEAD past its PR head is still nothing new: the PR is MERGED and the commits after it hold no
/// file the base lacks (`ahead` 0: a merge of the default branch, or the squashed commits a deleted
/// PR branch no longer holds). ar-5151: dotfiles-agent-4 on razer-laptop merged origin/main after
/// #2798 and read STALLED "commits after merged PR" for four days. Only a measured 0 counts:
/// ahead_files reads 0 when HEAD has no merge base with the base, so `based` (1: HEAD shares
/// history with the base) must hold too.
pub fn merged_inpr(state: &str, ahead: &str, based: &str) -> bool {
    state == "MERGED" && ahead == "0" && based == "1"
}

/// "behind conflicts fork": the commits on `base` this branch lacks, whether merging the base in
/// would conflict (yes|no, `-` when merge-tree could not say), and on a conflict the merge base
/// (else `-`). merge-tree touches no checkout. The merge base moves only when the branch takes the
/// base in, so it names one conflict across pushes and the base moving on.
pub fn sync_facts(dir: &str, base: &str) -> String {
    let Some(behind) = git_out(dir, &["rev-list", "--count", &format!("HEAD..{base}")]) else {
        return "- - -".into();
    };
    let mut conflicts = "no";
    if behind.parse::<i64>().is_ok_and(|n| n > 0) {
        let code = crate::status(
            Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(["merge-tree", "--write-tree", "--no-messages", base, "HEAD"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null()),
        )
        .ok()
        .and_then(|s| s.code());
        conflicts = match code {
            Some(0) => "no",
            Some(1) => "yes",
            _ => "-",
        };
    }
    let fork = (conflicts == "yes")
        .then(|| git_out(dir, &["merge-base", base, "HEAD"]))
        .flatten()
        .filter(|f| !f.is_empty())
        .unwrap_or_else(|| "-".into());
    format!("{behind} {conflicts} {fork}")
}

// A PR-store row is the TSV "branch number state ci head_oid red": `field` reads one cell.

fn is_open(row: &str) -> bool {
    field(row, 2) == "OPEN"
}

/// Every PR-store row of `dir`'s repo, newest first, after this pass's fill; None for no origin or an
/// empty list. A PR looked up by its number is read here, whatever branch heads it (held.rs pr_now).
pub(super) fn all_rows(p: &Pass, dir: &str) -> Option<Vec<String>> {
    let key = runs::prs_key(dir, p.cache)?;
    super::fills::prs_fill(p, dir, &key);
    if !nonempty(Path::new(&key)) {
        return None;
    }
    let text = String::from_utf8_lossy(&std::fs::read(&key).ok()?).into_owned();
    Some(text.lines().map(str::to_string).collect())
}

/// The rows of `all_rows` a checkout is read from. A PR headed by the default branch is no session's own, so
/// its row is left out: a release PR (develop -> main) has the head of every clean checkout on the
/// default branch tip, which then read it as open work and kept the session (ar-11181).
fn store_rows(p: &Pass, dir: &str) -> Option<Vec<String>> {
    let mut rows = all_rows(p, dir)?;
    let base = git::default_base(dir, &p.base());
    rows.retain(|r| field(r, 0) != after_slash(&base));
    Some(rows)
}

/// The PR-store row of the PR that holds this clone's HEAD, or None; never one headed by the
/// default branch (`store_rows`). A PR the session owns (`own`: its
/// items record it or its transcript opened it, `proof::own_prs`) whose head holds HEAD wins first:
/// stacked PRs of two sessions share commits, and only ownership says whose a shared HEAD is
/// (ar-10315, `prs::head_row`). Else a PR whose head commit is
/// HEAD wins whatever its head branch is: a slot branch is reused and its work can go out on
/// another branch (2026-11-07: agent-20 landed as #1500 via all-sources-p5-scoring, and the older
/// closed #1490 of the same name was named the blocker). Else an open PR of the local or upstream
/// branch name whose head holds HEAD, else the newest of them, except a closed one that does not
/// hold HEAD: that is an old PR. Open first: slot branch `agent-69` with upstream
/// refactor/ar-88-delete-batch-rerun read the bare name's old merged #2125, not the open #2014 its
/// upstream heads, and its row "no PR" (ar-1582). A worker's checkout passes its `head` and
/// `up`stream branch; `dir` is then this machine's clone of its repo, which may not have that head.
pub fn pr_of_head(
    p: &Pass,
    dir: &str,
    branch: &str,
    head: &str,
    up: &str,
    own: &str,
) -> Option<String> {
    let (head, up) = if head.is_empty() {
        let head = git_out(dir, &["rev-parse", "HEAD"])?;
        let up = git_out(
            dir,
            &[
                "rev-parse",
                "--abbrev-ref",
                "--symbolic-full-name",
                "@{upstream}",
            ],
        )
        .unwrap_or_default();
        (head, after_slash(&up).to_string())
    } else {
        (head.to_string(), up.to_string())
    };
    let rows = store_rows(p, dir)?;
    let own: Vec<String> = own.split_whitespace().map(str::to_string).collect();
    if let Some(hit) = prs::head_row(&rows, dir, &head, &own) {
        return Some(hit);
    }
    let named: Vec<&String> = rows
        .iter()
        .filter(|r| field(r, 0) == branch || (!up.is_empty() && field(r, 0) == up))
        .collect();
    if let Some(hit) = named
        .iter()
        .find(|r| is_open(r) && is_ancestor(dir, &head, field(r, 4)))
    {
        return Some((*hit).clone());
    }
    named
        .into_iter()
        .find(|r| field(r, 2) != "CLOSED" || is_ancestor(dir, &head, field(r, 4)))
        .cloned()
}

/// The row git_facts reads: `pr_of_head`'s, unless HEAD has files the base lacks and that PR is
/// missing, or finished without holding HEAD; then the open PR whose head holds HEAD
/// (`pr_holding_head`) when there is one, else the merged one. Work that went out on another head
/// branch is found by HEAD, not by the slot name's old PR (ar-1582). A review session's slot sits
/// on the PR head it reviewed; once the PR takes more commits and squash-merges, no head is HEAD
/// and the reviewed files differ from the base, so only the merged holder says it landed
/// (ar-11559: agent-28 on #6760 read STALLED "files not on the default branch"); the merged scan
/// walks every squashed branch, measured: 0.27 s CPU on dotfiles' 6145 merged heads, and runs only
/// for a HEAD with files ahead that no open PR holds. A finished PR whose head this clone lacks
/// stays: nothing says it does not hold HEAD. A HEAD this clone lacks (a worker's unpushed one) is held
/// by no PR here, so it scans none. A worker's checkout passes its `head` and `up`stream.
pub fn pr_for_head(
    p: &Pass,
    dir: &str,
    branch: &str,
    ahead: &str,
    head: &str,
    up: &str,
    own: &str,
) -> Option<String> {
    let at = if head.is_empty() { "HEAD" } else { head };
    let ahead_n = ahead.parse::<i64>().unwrap_or(0);
    // A HEAD on the base is held by every later PR, so ownership counts only with files ahead.
    let row = pr_of_head(p, dir, branch, head, up, if ahead_n > 0 { own } else { "" });
    let (s, o) = row
        .as_deref()
        .map_or(("", ""), |r| (field(r, 2), field(r, 4)));
    if !(ahead_n > 0 && has_commit(dir, at)) {
        return row;
    }
    if row.is_none() || (s != "OPEN" && has_commit(dir, o) && !is_ancestor(dir, at, o)) {
        if let Some(held) = pr_holding_head(p, dir, at).or_else(|| merged_holding_head(p, dir, at))
        {
            return Some(held);
        }
    }
    row
}

/// The row of the oldest OPEN PR whose head holds this clone's HEAD (the nearest of a stack, which
/// lands it first), or None. A stacked branch has no PR of its own when its commits went out inside
/// the PR of the branch built on it (ar-82: agent-51 feat/tourney-daily-cap inside #1674).
/// `pr_for_head` asks only when HEAD has files the base lacks, so a HEAD still on the base, held by
/// every PR, never asks. A worker's checkout passes its `head`, as `pr_of_head`.
/// One walk answers for every open PR: the heads this clone has (cat-file), then those that descend
/// from HEAD (rev-list --ancestry-path lists a tip only when HEAD is its ancestor), where a
/// merge-base call per PR cost 230 ms on dotfiles' 57 open PRs (ar-8333).
pub fn pr_holding_head(p: &Pass, dir: &str, head: &str) -> Option<String> {
    holding_head(p, dir, head, is_open)
}

/// The row of the oldest MERGED PR into the default branch whose head holds HEAD, or None. A PR
/// merged into another base (a stack, a develop branch) has not landed what it holds, so only a
/// PR the store's `bases` file (prs_store::fill) names with the default branch counts.
fn merged_holding_head(p: &Pass, dir: &str, head: &str) -> Option<String> {
    let key = runs::prs_key(dir, p.cache)?;
    let base = git::default_base(dir, &p.base());
    let base = after_slash(base.trim_end_matches('\n'));
    let bases = std::fs::read_to_string(format!("{key}.bases")).unwrap_or_default();
    let landed: Vec<&str> = bases
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .filter(|(_, b)| !base.is_empty() && *b == base)
        .map(|(n, _)| n)
        .collect();
    if landed.is_empty() {
        return None;
    }
    holding_head(p, dir, head, |r| {
        field(r, 2) == "MERGED" && landed.contains(&field(r, 1))
    })
}

/// `pr_holding_head` over the rows `keep` passes. The heads go to rev-list on stdin: dotfiles had
/// 6145 merged ones, about 250 KB, past a 256 KB argv limit as the list grows.
fn holding_head(p: &Pass, dir: &str, head: &str, keep: impl Fn(&str) -> bool) -> Option<String> {
    let head = no_lazy_out(
        dir,
        &["rev-parse", "-q", "--verify", &format!("{head}^{{commit}}")],
    )?;
    let rows = store_rows(p, dir)?;
    let tips: Vec<&str> = rows
        .iter()
        .filter(|r| keep(r))
        .map(|r| field(r, 4))
        .collect();
    let heads = commits_among(dir, &tips);
    if heads.is_empty() {
        return None;
    }
    let not_head = format!("^{head}");
    let desc = git_stdin(
        dir,
        &["rev-list", "--ancestry-path", "--stdin", &not_head],
        heads.join("\n") + "\n",
    )?;
    let mut held: Vec<&str> = vec![head.as_str()];
    held.extend(desc.lines().filter(|l| !l.is_empty()));
    // Rows are newest first, so the last hit is the oldest.
    rows.iter()
        .rev()
        .find(|r| keep(r) && held.contains(&field(r, 4)))
        .cloned()
}

fn no_lazy_out(dir: &str, args: &[&str]) -> Option<String> {
    stdout_of(
        Command::new("git")
            .env("GIT_NO_LAZY_FETCH", "1")
            .arg("-C")
            .arg(dir)
            .args(args),
    )
}

/// Which of `shas` are commits `dir` has: one `cat-file --batch-check`, not a call a sha.
fn commits_among(dir: &str, shas: &[&str]) -> Vec<String> {
    let args = ["cat-file", "--batch-check=%(objectname) %(objecttype)"];
    git_stdin(dir, &args, shas.join("\n") + "\n")
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let (sha, kind) = l.split_once(' ')?;
            (kind == "commit").then(|| sha.to_string())
        })
        .collect()
}

/// git `args` in `dir` with `input` on stdin and no lazy fetch: its stdout, None when it would
/// not start or exited non-zero.
fn git_stdin(dir: &str, args: &[&str], input: String) -> Option<String> {
    let mut child = crate::spawn(
        Command::new("git")
            .env("GIT_NO_LAZY_FETCH", "1")
            .arg("-C")
            .arg(dir)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null()),
    )
    .ok()?;
    // Written on its own thread: git answers a line as it reads one, so a long list would fill
    // the pipe both ways.
    let feeder = child.stdin.take().map(|mut stdin| {
        std::thread::spawn(move || {
            let _ = stdin.write_all(input.as_bytes());
        })
    });
    let mut text = String::new();
    if let Some(mut out) = child.stdout.take() {
        let mut bytes = Vec::new();
        let _ = out.read_to_end(&mut bytes);
        text = String::from_utf8_lossy(&bytes).into_owned();
    }
    let ok = child.wait().is_ok_and(|s| s.success());
    if let Some(f) = feeder {
        let _ = f.join();
    }
    ok.then_some(text)
}

/// What one checkout's row reads from the shared panel lib in one call: its dirty paths (one per
/// line, `\x1e` after them) and its unlanded-file count. `PB` is the superproject's base, which
/// `unlanded_files` reads for a submodule's pin (empty for a checkout that is none).
const CHECKOUT_READS: &str = r#". "$1/fleet-worker-panel.sh" && { rb() { printf '%s\n' "$PB"; }
dirty_paths "$2" "$3" "$4" "$5"; printf '\036%s\n' "$(unlanded_files "$2" "$5" rb)"; }"#;

/// The dirty paths and the unlanded-file count of `dir` against `base` (fleet-worker-panel.sh
/// `dirty_paths` and `unlanded_files`, the rules every fleet worker reads too).
fn checkout_reads(
    lib_dir: &str,
    base_of: impl FnOnce(&str) -> String,
    dir: &str,
    edited: &str,
    foreign: &str,
    base: &str,
) -> (String, String) {
    let sup = git_out(dir, &["rev-parse", "--show-superproject-working-tree"]).unwrap_or_default();
    let pb = if sup.is_empty() {
        String::new()
    } else {
        base_of(&sup)
    };
    let out = crate::output(
        Command::new("bash")
            .args([
                "-c",
                CHECKOUT_READS,
                "_",
                lib_dir,
                dir,
                edited,
                foreign,
                base,
            ])
            .env("PB", pb)
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    )
    .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
    .unwrap_or_default();
    let (paths, ahead) = out.rsplit_once('\x1e').unwrap_or(("", "0"));
    let ahead = ahead.trim();
    let ahead = if ahead.parse::<i64>().is_ok() {
        ahead
    } else {
        "0"
    };
    (paths.trim_end_matches('\n').to_string(), ahead.to_string())
}

/// How many dirty paths `dir` holds now and how many files off `base`, outside a pass: `base_of` reads a
/// submodule's superproject.
pub(super) fn unlanded_here(
    lib_dir: &str,
    dir: &str,
    base: &str,
    base_of: impl FnOnce(&str) -> String,
) -> (usize, usize) {
    let (paths, ahead) = checkout_reads(lib_dir, base_of, dir, "", "", base);
    (paths.lines().count(), ahead.parse().unwrap_or(0))
}

/// The cells git_facts and worker_git_facts end in, from a PR row (None for no PR).
struct Pr {
    branch: String,
    number: String,
    state: String,
    ci: String,
    oid: String,
    red: String,
}

impl Pr {
    fn of(row: Option<&str>) -> Pr {
        let f = |i| row.map_or("", |r| field(r, i)).to_string();
        Pr {
            branch: f(0),
            number: f(1),
            state: f(2),
            ci: f(3),
            oid: f(4),
            red: f(5),
        }
    }

    /// The CI cell: an open PR's reads the run ledger (`open_pr_ci`), any other keeps the store's.
    fn ci_cell(&self, p: &Pass, dir: &str, shell: &str, chain: &str) -> String {
        if self.state != "OPEN" {
            return self.ci.clone();
        }
        runs::open_pr_ci(
            p,
            &OpenCi {
                dir,
                branch: &self.branch,
                pr: &self.number,
                oid: &self.oid,
                ci: &self.ci,
                red: &self.red,
                shell,
                chain,
            },
        )
    }
}

/// `-` for an empty cell.
pub(super) fn dash(s: &str) -> &str {
    if s.is_empty() {
        "-"
    } else {
        s
    }
}

/// What `git_facts` is asked about one checkout.
pub struct Checkout<'a> {
    pub dir: &'a str,
    /// The files the session edited, one absolute path per line.
    pub edited: &'a str,
    /// The open job of the session's background shell, `-` for none.
    pub shell: &'a str,
    /// chain_hold's answer.
    pub chain: &'a str,
    /// 1 for a repo the session edited that is not its cwd (dirty_paths).
    pub foreign: &'a str,
    /// The session's own PR numbers, space-separated (`proof::own_prs`): pr_of_head reads them first.
    pub own: &'a str,
    /// The stores' roots, ":<root>:<root>:" (store_tops): work in one lands on its own.
    pub tops: &'a str,
}

/// Whether the checkout's HEAD is in its PR: the PR head or behind it. An unknown oid means the
/// remote holds commits this clone lacks, which is also "nothing new here". HEAD already in the
/// base is landed too: a reused slot branch keeps its name, so its newest PR by name is an old one
/// whose head this HEAD has moved past.
fn head_in_pr(d: &str, pr: &Pr, base: &str) -> bool {
    if pr.oid.is_empty() {
        return true;
    }
    let head = git_out(d, &["rev-parse", "HEAD"]).unwrap_or_default();
    head == pr.oid
        || !has_commit(d, &pr.oid)
        || is_ancestor(d, "HEAD", &pr.oid)
        || is_ancestor(d, "HEAD", base)
}

/// "1" when HEAD and `base` share a merge base (merged_inpr's third word), else "".
fn based_on(d: &str, base: &str) -> String {
    if git_out(d, &["merge-base", "HEAD", base]).is_some() {
        "1".into()
    } else {
        String::new()
    }
}

/// One session's facts as the session_bucket arguments after status/plan/asks/heavy/idle, plus
/// branch, sync, the PR head and the dirty names (last: they may hold spaces):
/// "git dirty ahead pr state ci in_pr branch behind conflicts fork oid names".
pub fn git_facts(p: &Pass, c: &Checkout) -> String {
    let d = c.dir;
    if !Path::new(d).is_dir() {
        return "gone 0 0 - - - 1 - - - - - -".into();
    }
    if !git_ok(d, &["rev-parse", "--git-dir"]) {
        return "0 0 0 - - - 1 - - - - - -".into();
    }
    let branch = git_out(d, &["rev-parse", "--abbrev-ref", "HEAD"]).unwrap_or_default();
    // A session working in a store reads other writers' files and store-sync's unpushed commit
    // there (ar-3883).
    let top = git_out(d, &["rev-parse", "--show-toplevel"]).unwrap_or_default();
    if !top.is_empty() && c.tops.contains(&format!(":{top}:")) {
        return format!("1 0 0 - - - 1 {} 0 no - - -", dash(&branch));
    }
    git::tick_fetch(d, p.cache);
    let base = git::default_base(d, &p.base())
        .trim_end_matches('\n')
        .to_string();
    let (paths, ahead) = checkout_reads(
        p.lib_dir,
        |sup| pass_base(p, sup),
        d,
        c.edited,
        c.foreign,
        &base,
    );
    let dirty = if paths.is_empty() {
        0
    } else {
        paths.lines().count()
    };
    let pr = Pr::of(pr_for_head(p, d, &branch, &ahead, "", "", c.own).as_deref());
    let ci = pr.ci_cell(p, d, c.shell, c.chain);
    let inpr = head_in_pr(d, &pr, &base) || merged_inpr(&pr.state, &ahead, &based_on(d, &base));
    format!(
        "1 {dirty} {ahead} {} {} {} {} {} {} {} {}",
        dash(&pr.number),
        dash(&pr.state),
        dash(&ci),
        u8::from(inpr),
        dash(&branch),
        sync_facts(d, &base),
        dash(&pr.oid),
        dirty_names(&paths)
    )
}

/// The path of this machine's clone of the repo a worker's checkout is in, or None: the worker's
/// main checkout `dir` (a worker clones each repo where this machine has it, the roster's
/// fleet_repos) when it is here with the same origin repo (`url_repo`, so an https and an ssh
/// spelling match). Repo-wide reads (the PR store, main health, the run ledger) go through it;
/// nothing reads its tree as the worker's.
pub fn worker_clone(dir: &str, url: &str) -> Option<String> {
    if dir.is_empty() || url.is_empty() {
        return None;
    }
    let here = agent_core::forge::remote::name_url(dir)?;
    (here == url || url_repo(&here) == url_repo(url)).then(|| dir.to_string())
}

/// The cells of a worker's `git` read (fleet-worker-panel.sh): host, in, origin, branch, head,
/// upstream, unpushed, ahead, based (1/0), then each dirty path. None for a row that is not
/// the JSON the lib writes, which jq read as no fields.
fn worker_cells(row: &str) -> Option<Vec<String>> {
    let v = json::parse(row)?;
    if !matches!(v, Value::Obj(_)) {
        return None;
    }
    let or = |v: &Value, key: &str, alt: &str| -> String {
        let a = Value::Str(alt.to_string());
        v.or(key, &a).text()
    };
    let empty = Value::Obj(Vec::new());
    let git = v.or("git", &empty);
    if !matches!(git, Value::Obj(_)) {
        // jq printed the host before it failed on the rest, so the gap names the real host.
        return Some(vec![or(&v, "host", "a worker")]);
    }
    let zero = Value::Num(0.0);
    let mut cells = vec![
        or(&v, "host", "a worker"),
        or(git, "in", "-"),
        or(git, "origin", "-"),
        or(git, "branch", "-"),
        or(git, "head", ""),
        or(git, "upstream", ""),
        git.or("unpushed", &zero).text(),
        git.or("ahead", &zero).text(),
        if git.at("based") == &Value::Bool(true) {
            "1".into()
        } else {
            "0".into()
        },
    ];
    let dirty = git.at("dirty");
    for d in dirty.items() {
        // jq prints each on its own line, so one with a newline in it reads as several.
        cells.extend(d.text().split('\n').map(str::to_string));
    }
    Some(cells)
}

/// `head_in_pr` on a worker: HEAD is in the PR as git_facts reads it when this clone has HEAD (it
/// was pushed); a HEAD only the worker has is in it unless it carries commits no remote holds.
fn worker_head_in_pr(p: &Pass, clone: &str, head: &str, pr: &Pr, unpushed: i64) -> bool {
    if pr.oid.is_empty() || pr.oid == "-" || head == pr.oid {
        return true;
    }
    if !has_commit(clone, head) {
        return unpushed <= 0;
    }
    !has_commit(clone, &pr.oid)
        || is_ancestor(clone, head, &pr.oid)
        || is_ancestor(
            clone,
            head,
            git::default_base(clone, &p.base()).trim_end_matches('\n'),
        )
}

/// `git_facts`' line for a session on a fleet worker, from the `git` the worker read
/// (fleet-worker-panel.sh) in its `row`, its PR looked up in `clone`'s PR store (`-` for none) by
/// its head and branch as `pr_of_head` does; a checkout with no commit has no PR. HEAD is in the PR
/// as git_facts reads it when this clone has HEAD (it was pushed); a HEAD only the worker has is in
/// it unless it carries commits no remote holds. behind, conflicts and fork are not read on a
/// worker (-). A row with no `git`, or a repo with no clone here, is a read with a gap: named
/// unreadable and blind_row, so tick keeps the row's last cells.
pub fn worker_git_facts(
    p: &Pass,
    row: &str,
    clone: &str,
    shell: &str,
    chain: &str,
    own: &str,
) -> String {
    let f = worker_cells(row).unwrap_or_default();
    let cell = |i: usize| f.get(i).map_or("", String::as_str);
    let g = if cell(1).is_empty() { "-" } else { cell(1) };
    let g = if matches!(g, "gone" | "0" | "1") {
        g
    } else {
        let host = if cell(0).is_empty() {
            "a worker"
        } else {
            cell(0)
        };
        p.unreadable(&format!("git facts on {host}"));
        p.blind_row();
        "0"
    };
    if g != "1" {
        return format!("{g} 0 0 - - - 1 - - - - - -");
    }
    let branch = dash(cell(3));
    let (head, up) = (cell(4), cell(5));
    let unpushed = cell(6).parse::<i64>().unwrap_or(0);
    let (ahead, based) = (cell(7), cell(8));
    let ahead = if ahead.is_empty() { "0" } else { ahead };
    let based = if based.is_empty() { "0" } else { based };
    let dirty_paths: Vec<&str> = f.iter().skip(9).map(String::as_str).collect();
    let paths = dirty_paths.join("\n");
    let mut pr = Pr::of(None);
    let mut ci = String::new();
    if clone == "-" {
        p.unreadable(&format!("PR store for {} (no clone here)", cell(2)));
        p.blind_row();
    } else if !head.is_empty() {
        pr = Pr::of(pr_for_head(p, clone, branch, ahead, head, up, own).as_deref());
        ci = pr.ci_cell(p, clone, shell, chain);
    }
    let inpr =
        worker_head_in_pr(p, clone, head, &pr, unpushed) || merged_inpr(&pr.state, ahead, based);
    format!(
        "1 {} {ahead} {} {} {} {} {branch} - - - {} {}",
        dirty_paths.len(),
        dash(&pr.number),
        dash(&pr.state),
        dash(&ci),
        u8::from(inpr),
        dash(&pr.oid),
        dirty_names(&paths)
    )
}

/// Each checkout stow deploys (the two dotfiles-drift reads: `public`, `private`) that is not on
/// its default branch. Worktrees are never in it: a branch is what they are for. The local answer
/// (merge_proof_branch) settles the usual case, so a clean pass costs no gh call. Each is its real
/// path, which is how a session's cwd reads.
pub fn off_default_checkouts(p: &Pass, checkouts: &[&str]) -> Vec<String> {
    let mut off = Vec::new();
    for d in checkouts {
        if d.is_empty() || !Path::new(d).join(".git").exists() {
            continue;
        }
        let cur = git_out(d, &["symbolic-ref", "-q", "--short", "HEAD"]).unwrap_or_default();
        let rem = git::canonical_remote(d, p.cache);
        if !cur.is_empty() && cur == git::merge_proof_branch(&rem, d) {
            continue;
        }
        let base = git::default_base(d, &p.base());
        if cur != after_slash(base.trim_end_matches('\n')) {
            if let Ok(real) = std::fs::canonicalize(d) {
                off.push(real.to_string_lossy().into_owned());
            }
        }
    }
    off
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::Scratch;

    #[test]
    fn dirty_names_lists_the_first_few() {
        assert_eq!(dirty_names(""), "-");
        assert_eq!(dirty_names("\n \n"), "-");
        assert_eq!(dirty_names("a"), "a");
        assert_eq!(dirty_names("a\nb\nc"), "a, b, c");
        assert_eq!(dirty_names("a\n\nb\nc\nd\ne"), "a, b, c, +2 more");
        assert_eq!(dirty_names("my file\nb"), "my file, b");
    }

    #[test]
    fn merged_inpr_needs_merged_zero_ahead_and_a_base() {
        assert!(merged_inpr("MERGED", "0", "1"));
        assert!(!merged_inpr("OPEN", "0", "1"));
        assert!(!merged_inpr("MERGED", "2", "1"));
        assert!(!merged_inpr("MERGED", "0", ""));
        assert!(!merged_inpr("MERGED", "0", "0"));
        assert!(!merged_inpr("", "0", "1"));
        assert!(!merged_inpr("-", "0", "1"));
    }

    fn git(dir: &str, args: &[&str]) {
        let ok = crate::status(
            Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(["-c", "user.email=t@t", "-c", "user.name=t"])
                .args(args)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .stdout(Stdio::null())
                .stderr(Stdio::null()),
        )
        .is_ok_and(|s| s.success());
        assert!(ok, "git {args:?}");
    }

    fn commit(dir: &str, file: &str) {
        std::fs::write(Path::new(dir).join(file), file).unwrap();
        git(dir, &["add", file]);
        git(dir, &["commit", "-qm", file]);
    }

    fn repo(name: &str) -> (Scratch, String) {
        let s = Scratch::new(name);
        let dir = s.0.to_string_lossy().into_owned();
        git(&dir, &["init", "-q", "-b", "main"]);
        commit(&dir, "a");
        (s, dir)
    }

    #[test]
    fn sync_facts_counts_behind_and_names_a_conflict() {
        let (_s, dir) = repo("gf-sync");
        assert_eq!(sync_facts(&dir, "main"), "0 no -");
        git(&dir, &["checkout", "-qb", "topic"]);
        commit(&dir, "b");
        git(&dir, &["checkout", "-q", "main"]);
        std::fs::write(Path::new(&dir).join("b"), "other").unwrap();
        git(&dir, &["add", "b"]);
        git(&dir, &["commit", "-qm", "b on main"]);
        git(&dir, &["checkout", "-q", "topic"]);
        let fork = git_out(&dir, &["merge-base", "main", "HEAD"]).unwrap();
        assert_eq!(sync_facts(&dir, "main"), format!("1 yes {fork}"));
        assert_eq!(sync_facts(&dir, "nope"), "- - -");
    }

    #[test]
    fn sync_facts_reads_a_clean_merge_as_no_conflict() {
        let (_s, dir) = repo("gf-sync-clean");
        git(&dir, &["checkout", "-qb", "topic"]);
        commit(&dir, "b");
        git(&dir, &["checkout", "-q", "main"]);
        commit(&dir, "c");
        git(&dir, &["checkout", "-q", "topic"]);
        assert_eq!(sync_facts(&dir, "main"), "1 no -");
    }

    #[test]
    fn has_commit_reads_a_missing_commit_as_absent() {
        let (_s, dir) = repo("gf-has");
        let head = git_out(&dir, &["rev-parse", "HEAD"]).unwrap();
        assert!(has_commit(&dir, &head));
        assert!(has_commit(&dir, "HEAD"));
        assert!(!has_commit(&dir, &"0".repeat(40)));
        assert!(!has_commit(&dir, ""));
    }

    #[test]
    fn commits_among_keeps_the_commits_the_clone_has() {
        let (_s, dir) = repo("gf-batch");
        let head = git_out(&dir, &["rev-parse", "HEAD"]).unwrap();
        let tree = git_out(&dir, &["rev-parse", "HEAD^{tree}"]).unwrap();
        let none = "0".repeat(40);
        let got = commits_among(&dir, &[&head, &none, &tree, ""]);
        assert_eq!(got, vec![head]);
    }

    #[test]
    fn worker_clone_matches_the_origin_repo_across_spellings() {
        let (_s, dir) = repo("gf-clone");
        assert_eq!(worker_clone(&dir, "git@github.com:o/r.git"), None);
        git(
            &dir,
            &["remote", "add", "origin", "https://github.com/o/r.git"],
        );
        assert_eq!(
            worker_clone(&dir, "git@github.com:o/r.git"),
            Some(dir.clone())
        );
        assert_eq!(
            worker_clone(&dir, "https://github.com/o/r.git"),
            Some(dir.clone())
        );
        assert_eq!(worker_clone(&dir, "https://github.com/o/other.git"), None);
        assert_eq!(worker_clone(&dir, ""), None);
        assert_eq!(worker_clone("", "x"), None);
    }

    #[test]
    fn worker_cells_read_the_row_as_jq_did() {
        let row = r#"{"host":"razer","git":{"in":1,"origin":"o","branch":"b","head":"abc","upstream":"u","unpushed":2,"ahead":3,"based":true,"dirty":["x","y z"]}}"#;
        assert_eq!(
            worker_cells(row).unwrap(),
            ["razer", "1", "o", "b", "abc", "u", "2", "3", "1", "x", "y z"]
        );
        let bare = worker_cells(r#"{"git":{}}"#).unwrap();
        assert_eq!(bare, ["a worker", "-", "-", "-", "", "", "0", "0", "0"]);
        assert_eq!(worker_cells("{}").unwrap()[1], "-");
        assert_eq!(worker_cells("not json"), None);
        assert_eq!(worker_cells(r#"{"host":"h","git":"x"}"#).unwrap(), ["h"]);
    }

    /// A repo on `topic` with three commits (b, c, d over main's a), HEAD detached at b; the
    /// shas of b, c, d, and a commit on its own branch `other`.
    struct Stack {
        _repo: Scratch,
        _cache: Scratch,
        dir: String,
        cache: String,
        shas: [String; 3],
        other: String,
    }

    fn stack(name: &str, rows: impl Fn(&[String; 3], &str) -> String) -> Stack {
        let (repo, dir) = repo(&format!("{name}-r"));
        git(
            &dir,
            &["remote", "add", "origin", "https://github.com/o/r.git"],
        );
        git(&dir, &["checkout", "-qb", "other"]);
        commit(&dir, "o");
        let other = git_out(&dir, &["rev-parse", "HEAD"]).unwrap();
        git(&dir, &["checkout", "-q", "main"]);
        git(&dir, &["checkout", "-qb", "topic"]);
        let mut shas = Vec::new();
        for f in ["b", "c", "d"] {
            commit(&dir, f);
            shas.push(git_out(&dir, &["rev-parse", "HEAD"]).unwrap());
        }
        let shas: [String; 3] = shas.try_into().unwrap();
        git(&dir, &["checkout", "-q", &shas[0]]);
        let cache = Scratch::new(&format!("{name}-c"));
        let c = cache.0.to_string_lossy().into_owned();
        let key = runs::prs_key(&dir, &c).unwrap();
        std::fs::write(&key, rows(&shas, &other)).unwrap();
        Stack {
            _repo: repo,
            _cache: cache,
            dir,
            cache: c,
            shas,
            other,
        }
    }

    fn rows(shas: &[String; 3], other: &str) -> String {
        format!(
            "feat-top\t3\tOPEN\t-\t{}\t-\nfeat-mid\t2\tOPEN\t-\t{}\t-\nold\t1\tCLOSED\t-\t{other}\t-\n",
            shas[2], shas[1]
        )
    }

    fn pass(s: &Stack) -> Pass<'_> {
        super::super::fills::tests::pass(&s.cache, "")
    }

    #[test]
    fn pr_of_head_prefers_the_pr_whose_head_is_head_then_the_named_open_one() {
        let s = stack("gf-of", rows);
        let p = pass(&s);
        // HEAD is b: no PR heads on it, so the named PR that holds it is found by name.
        let by_name = pr_of_head(&p, &s.dir, "feat-mid", "", "", "").unwrap();
        assert_eq!(field(&by_name, 1), "2");
        // HEAD is a PR's head: it wins whatever the branch is called.
        let by_head = pr_of_head(&p, &s.dir, "whatever", &s.shas[2], "", "").unwrap();
        assert_eq!(field(&by_head, 1), "3");
        // A closed PR that does not hold HEAD is an old one; no other row is named.
        assert_eq!(pr_of_head(&p, &s.dir, "old", "", "", ""), None);
        assert_eq!(pr_of_head(&p, &s.dir, "nobody", "", "", ""), None);
        // The upstream name is looked up too.
        let by_up = pr_of_head(&p, &s.dir, "nobody", &s.shas[0], "feat-top", "").unwrap();
        assert_eq!(field(&by_up, 1), "3");
    }

    #[test]
    fn pr_of_head_reads_the_sessions_own_pr_first_and_only_with_files_ahead() {
        let s = stack("gf-own", rows);
        let p = pass(&s);
        // HEAD is b, which both open PRs hold: the name says #2, ownership says #3 (ar-10315).
        let named = pr_of_head(&p, &s.dir, "feat-mid", "", "", "").unwrap();
        assert_eq!(field(&named, 1), "2");
        let owned = pr_of_head(&p, &s.dir, "feat-mid", "", "", "7 3").unwrap();
        assert_eq!(field(&owned, 1), "3");
        // pr_for_head hands the owned numbers on only for a HEAD with files ahead of the base.
        let ahead = pr_for_head(&p, &s.dir, "feat-mid", "2", "", "", "3").unwrap();
        assert_eq!(field(&ahead, 1), "3");
        let on_base = pr_for_head(&p, &s.dir, "feat-mid", "0", "", "", "3").unwrap();
        assert_eq!(field(&on_base, 1), "2");
    }

    /// ar-11181: platform-agent-5, clean on the develop tip, was given the develop -> main release
    /// PR, whose head is that commit, and read keep.
    #[test]
    fn pr_of_head_gives_no_checkout_a_pr_headed_by_the_default_branch() {
        let (_r, dir) = repo("gf-release-r");
        git(
            &dir,
            &["remote", "add", "origin", "https://github.com/o/r.git"],
        );
        git(&dir, &["checkout", "-qb", "develop"]);
        commit(&dir, "b");
        git(&dir, &["update-ref", "refs/remotes/origin/develop", "HEAD"]);
        git(&dir, &["remote", "set-head", "origin", "develop"]);
        let head = git_out(&dir, &["rev-parse", "HEAD"]).unwrap();
        let c = Scratch::new("gf-release-c");
        let cache = c.0.to_string_lossy().into_owned();
        let key = runs::prs_key(&dir, &cache).unwrap();
        let release = format!("develop\t1931\tOPEN\t-\t{head}\t-\n");
        std::fs::write(&key, &release).unwrap();
        let p = super::super::fills::tests::pass(&cache, "");
        // By head, by name from the default branch or a slot branch tracking it, and by ownership.
        assert_eq!(pr_of_head(&p, &dir, "develop", "", "", ""), None);
        assert_eq!(pr_of_head(&p, &dir, "agent-5", "", "", ""), None);
        assert_eq!(pr_of_head(&p, &dir, "slot", &head, "develop", "1931"), None);
        assert_eq!(pr_for_head(&p, &dir, "develop", "0", "", "", "1931"), None);
        assert_eq!(pr_holding_head(&p, &dir, "HEAD"), None);
        // A lookup by number still finds it.
        assert_eq!(all_rows(&p, &dir).unwrap(), [release.trim_end()]);
        // Another branch's PR at the same head is still read.
        std::fs::write(&key, format!("{release}topic\t7\tOPEN\t-\t{head}\t-\n")).unwrap();
        let topic = pr_of_head(&p, &dir, "develop", "", "", "").unwrap();
        assert_eq!(field(&topic, 1), "7");
    }

    #[test]
    fn pr_of_head_with_no_origin_or_store_reads_nothing() {
        let (_r, dir) = repo("gf-of-none");
        let c = Scratch::new("gf-of-none-c");
        let cache = c.0.to_string_lossy().into_owned();
        let p = super::super::fills::tests::pass(&cache, "");
        assert_eq!(pr_of_head(&p, &dir, "topic", "", "", ""), None);
    }

    #[test]
    fn pr_holding_head_names_the_oldest_open_pr_above_head() {
        let s = stack("gf-hold", rows);
        let p = pass(&s);
        let [b, c, d] = &s.shas;
        let n = |h: &str| pr_holding_head(&p, &s.dir, h).map(|r| field(&r, 1).to_string());
        assert_eq!(n(b).as_deref(), Some("2"));
        assert_eq!(n(c).as_deref(), Some("2"));
        assert_eq!(n(d).as_deref(), Some("3"));
        assert_eq!(n(&s.other), None);
        assert_eq!(n(&"0".repeat(40)), None);
    }

    /// ar-8333: a closed PR whose head holds HEAD holds nothing, and HEAD is read from the clone.
    #[test]
    fn pr_holding_head_skips_a_closed_holder_and_reads_head_from_the_clone() {
        let s = stack("gf-hold-closed", |shas, _| {
            format!(
                "feat-top\t3\tOPEN\t-\t{}\t-\nshut\t1\tCLOSED\t-\t{}\t-\n",
                shas[2], shas[1]
            )
        });
        let p = pass(&s);
        let n = |h: &str| pr_holding_head(&p, &s.dir, h).map(|r| field(&r, 1).to_string());
        assert_eq!(n(&s.shas[0]).as_deref(), Some("3"));
        assert_eq!(n("HEAD").as_deref(), Some("3"));
    }

    /// The stack's rows with the slot branch agent-69's merged #9 on the head `slot` picks and
    /// the open #3 on d, which holds HEAD (b).
    fn slot_rows(slot: fn(&[String; 3], &str) -> String) -> impl Fn(&[String; 3], &str) -> String {
        move |shas: &[String; 3], other: &str| {
            format!(
                "agent-69\t9\tMERGED\t-\t{}\t-\nfeat-y\t3\tOPEN\t-\t{}\t-\n",
                slot(shas, other),
                shas[2]
            )
        }
    }

    /// ar-1582: slot branch agent-69 read the bare name's old merged #2125, not the open PR its
    /// work went out in. With files ahead, a finished PR of the slot's name that does not hold
    /// HEAD yields to the open PR that does. It stays when it holds HEAD, when its head is not in
    /// this clone, with nothing ahead, and for a worker's HEAD this clone lacks.
    #[test]
    fn pr_for_head_keeps_a_finished_pr_by_name_unless_it_misses_head() {
        let n = |s: &Stack, ahead: &str, head: &str| {
            pr_for_head(&pass(s), &s.dir, "agent-69", ahead, head, "", "")
                .map(|r| field(&r, 1).to_string())
        };
        let side = stack("gf-slot-side", slot_rows(|_, other| other.to_string()));
        assert_eq!(n(&side, "1", "").as_deref(), Some("3"));
        let b = side.shas[0].clone();
        assert_eq!(n(&side, "1", &b).as_deref(), Some("3"), "a worker's head");
        assert_eq!(n(&side, "0", "").as_deref(), Some("9"), "nothing ahead");
        let gone = "0".repeat(40);
        assert_eq!(
            n(&side, "1", &gone).as_deref(),
            Some("9"),
            "a head not here"
        );
        let holds = stack("gf-slot-holds", slot_rows(|shas, _| shas[2].clone()));
        assert_eq!(n(&holds, "1", "").as_deref(), Some("9"));
        let unknown = stack("gf-slot-unk", slot_rows(|_, _| "0".repeat(40)));
        assert_eq!(n(&unknown, "1", "").as_deref(), Some("9"));
    }

    /// ar-10315: two sessions on one HEAD under stacked PRs. An owned PR that holds HEAD wins; one
    /// that does not, or none, falls back to the oldest open holder.
    #[test]
    fn pr_for_head_falls_back_to_the_oldest_holder_when_the_owned_pr_misses_head() {
        let s = stack("gf-own-miss", rows);
        let p = pass(&s);
        let n = |head: &str, own: &str| {
            pr_for_head(&p, &s.dir, "slot", "1", head, "", own).map(|r| field(&r, 1).to_string())
        };
        assert_eq!(n("", "3").as_deref(), Some("3"));
        assert_eq!(n(&s.shas[0], "3").as_deref(), Some("3"), "a worker's head");
        assert_eq!(
            n("", "1").as_deref(),
            Some("2"),
            "owned, closed, not holding"
        );
        assert_eq!(n("", "12").as_deref(), Some("2"), "owned, not in the store");
        assert_eq!(n("", "").as_deref(), Some("2"));
    }

    /// ar-8487: on razer-laptop the tick's `cat-file -e` lazy-fetched a 56802-object pack from a
    /// blob:none clone and fleet-state.service timed out. A commit such a clone lacks reads
    /// absent to each probe pr_for_head makes: has_commit, the cat-file batch and merge-base.
    #[test]
    fn a_commit_a_blob_none_clone_lacks_reads_absent_not_lazy_fetched() {
        let (_src_s, src) = repo("gf-lazy-src");
        git(&src, &["config", "uploadpack.allowFilter", "true"]);
        git(&src, &["config", "uploadpack.allowAnySHA1InWant", "true"]);
        let s = Scratch::new("gf-lazy");
        let dir = s.0.join("c").to_string_lossy().into_owned();
        let url = format!("file://{src}");
        git(&src, &["clone", "-q", "--filter=blob:none", &url, &dir]);
        commit(&src, "late");
        let late = git_out(&src, &["rev-parse", "HEAD"]).unwrap();
        let head = git_out(&dir, &["rev-parse", "HEAD"]).unwrap();
        assert!(!has_commit(&dir, &late));
        assert!(commits_among(&dir, &[&late]).is_empty());
        assert!(!is_ancestor(&dir, &head, &late));
        // NEGATIVE CONTROL: the clone is partial, so a probe without the env fetches the commit.
        assert!(git_ok(
            &dir,
            &["cat-file", "-e", &format!("{late}^{{commit}}")]
        ));
        assert!(has_commit(&dir, &late));
    }

    #[test]
    fn pr_for_head_finds_work_that_went_out_on_another_branch() {
        let s = stack("gf-for", rows);
        let p = pass(&s);
        let n = |branch: &str, ahead: &str| {
            pr_for_head(&p, &s.dir, branch, ahead, "", "", "").map(|r| field(&r, 1).to_string())
        };
        // No PR of its own and files ahead: the open PR whose head holds HEAD.
        assert_eq!(n("slot", "1").as_deref(), Some("2"));
        // Nothing ahead: the by-name answer alone, which is none.
        assert_eq!(n("slot", "0"), None);
        assert_eq!(n("slot", "x"), None);
        // An open PR of its own name stays, held or not.
        assert_eq!(n("feat-mid", "1").as_deref(), Some("2"));
        // A closed PR of its own name that does not hold HEAD is replaced by the holder.
        assert_eq!(n("old", "1").as_deref(), Some("2"));
        // A worker's head this clone lacks is held by no PR here.
        let gone = "0".repeat(40);
        assert_eq!(pr_for_head(&p, &s.dir, "slot", "5", &gone, "", ""), None);
    }

    #[test]
    fn pr_for_head_falls_back_to_the_merged_pr_whose_head_holds_head() {
        let s = stack("gf-for-merged", |shas, _| {
            format!(
                "feat-top\t3\tMERGED\t-\t{}\t-\nfeat-dev\t2\tMERGED\t-\t{}\t-\n",
                shas[2], shas[1]
            )
        });
        let p = pass(&s);
        let key = runs::prs_key(&s.dir, &s.cache).unwrap();
        std::fs::write(format!("{key}.bases"), "3\tmain\n2\tdevelop\n").unwrap();
        let n = |head: &str| {
            pr_for_head(&p, &s.dir, "slot", "1", head, "", "").map(|r| field(&r, 1).to_string())
        };
        // No open PR holds HEAD: the merged one whose head descends from it does.
        assert_eq!(n(&s.shas[0]).as_deref(), Some("3"));
        assert_eq!(n(&s.shas[2]).as_deref(), Some("3"));
        // A HEAD no merged head holds has no PR.
        assert_eq!(n(&s.other), None);
        // Merged into develop is not landed, nor is a merge the store names no base for.
        std::fs::write(format!("{key}.bases"), "2\tdevelop\n").unwrap();
        assert_eq!(n(&s.shas[0]), None);
        std::fs::remove_file(format!("{key}.bases")).unwrap();
        assert_eq!(n(&s.shas[0]), None);
        // The open scan alone still skips it.
        assert_eq!(pr_holding_head(&p, &s.dir, &s.shas[0]), None);
    }

    /// The folder of fleet-worker-panel.sh, whose dirty_paths and unlanded_files git_facts sources.
    fn lib_dir() -> &'static str {
        const PANEL: &str = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../lib/fleet-worker-panel.sh"
        );
        PANEL.rsplit_once('/').unwrap().0
    }

    /// A worker's `git` read as fleet-worker-panel.sh's wp_git writes it, on branch feat/x.
    fn worker_row(main: &str, origin: &str, head: &str, unpushed: u32) -> String {
        format!(
            r#"{{"host":"w1","git":{{"in":1,"main":"{main}","origin":"{origin}","branch":"feat/x","head":"{head}","upstream":"feat/x","unpushed":{unpushed},"ahead":2,"dirty":[]}}}}"#
        )
    }

    #[test]
    fn a_workers_head_is_out_of_its_pr_only_with_commits_no_remote_holds() {
        let s = Scratch::new("gf-worker");
        let (origin, other) = (s.0.join("origin.git"), s.0.join("other.git"));
        let (origin, other) = (origin.to_str().unwrap(), other.to_str().unwrap());
        git(s.0.to_str().unwrap(), &["init", "-q", "--bare", origin]);
        git(s.0.to_str().unwrap(), &["clone", "-q", origin, "wt"]);
        let wt = s.0.join("wt").to_string_lossy().into_owned();
        let cache = s.0.join("pass").to_string_lossy().into_owned();
        std::fs::create_dir_all(&cache).unwrap();
        // The ledger does not sync this repo, so an open PR's CI cell is the store's.
        let sync = super::super::fills::tests::sync(&s.0, "exit 3");
        let p = super::super::fills::tests::pass(&cache, &sync);
        std::fs::write(
            runs::prs_key(&wt, &cache).unwrap(),
            "feat/x\t9\tOPEN\tPASS\toid-pr\n",
        )
        .unwrap();
        let facts = |row: &str, clone: &str| worker_git_facts(&p, row, clone, "-", "", "");
        // The PR head moved on and nothing on HEAD is unpushed: HEAD is in the PR.
        assert_eq!(
            facts(&worker_row(&wt, origin, "oid-old", 0), &wt),
            "1 0 2 9 OPEN PASS 1 feat/x - - - oid-pr -"
        );
        // Commits on HEAD no remote holds, and HEAD is not the PR head: commits after the PR.
        assert_eq!(
            facts(&worker_row(&wt, origin, "oid-new", 2), &wt),
            "1 0 2 9 OPEN PASS 0 feat/x - - - oid-pr -"
        );
        // No clone of its repo here: no PR, and the pass names the gap and keeps the row's cells.
        assert_eq!(worker_clone(&wt, other), None);
        assert_eq!(worker_clone(&wt, origin), Some(wt.clone()));
        assert_eq!(
            facts(&worker_row(&wt, other, "oid-new", 0), "-"),
            "1 0 2 - - - 1 feat/x - - - - -"
        );
        let unreadable = || std::fs::read_to_string(p.file("unreadable")).unwrap_or_default();
        assert!(unreadable()
            .lines()
            .any(|l| l == format!("PR store for {other} (no clone here)")));
        assert!(p.file("blind_row").exists());
        // A row that is not JSON is a read with a gap, never a checkout outside git.
        assert_eq!(facts("not json", &wt), "0 0 0 - - - 1 - - - - - -");
        assert!(unreadable().lines().any(|l| l == "git facts on a worker"));
        // A checkout with no commit has no PR: never this clone's HEAD and its PR in its place.
        assert_eq!(
            facts(&worker_row(&wt, origin, "", 0), &wt),
            "1 0 2 - - - 1 feat/x - - - - -"
        );
        // A HEAD this clone has was pushed, so commits the worker's remote refs lack are not after
        // the PR.
        git(&wt, &["commit", "-q", "--allow-empty", "-m", "c1"]);
        let head = git_out(&wt, &["rev-parse", "HEAD"]).unwrap();
        assert_eq!(
            facts(&worker_row(&wt, origin, &head, 2), &wt),
            "1 0 2 9 OPEN PASS 1 feat/x - - - oid-pr -"
        );
    }

    /// 2026-12-17 (ar-10315): two sessions sat on one HEAD under stacked PRs; a worker's facts carry
    /// the session's own PR through, and with none the oldest holder is read.
    #[test]
    fn a_workers_facts_read_the_pr_it_owns_on_a_shared_head() {
        let s = stack("gf-worker-own", rows);
        let p = pass(&s);
        let row = |head: &str| {
            format!(
                r#"{{"host":"w1","git":{{"in":1,"origin":"https://github.com/o/r.git","branch":"slot","head":"{head}","upstream":"","unpushed":0,"ahead":2,"dirty":[]}}}}"#
            )
        };
        let pr = |own: &str| {
            let out = worker_git_facts(&p, &row(&s.shas[0]), &s.dir, "-", "", own);
            out.split(' ').nth(3).unwrap().to_string()
        };
        assert_eq!(pr("3"), "3");
        assert_eq!(pr("7"), "2");
        assert_eq!(pr(""), "2");
    }

    /// The bare repos `gh.git` (the GitHub mirror) and `fj.git` (Forgejo), and `wt` cloned from the
    /// mirror with a `forgejo` remote and the mirror marker, branch fix/pxe changing site.yml off
    /// master, which Forgejo squash-merged as #1084 with a line the branch never had, then rewrote
    /// (ar-2587: neither ar-89's blob match nor ar-7881's patch-id finds it). Returns wt and fix/pxe.
    fn squashed_on_forgejo(s: &Scratch) -> (String, String) {
        let root = s.0.to_str().unwrap();
        for bare in ["gh.git", "fj.git"] {
            git(root, &["init", "-q", "--bare", bare]);
        }
        git(root, &["clone", "-q", &format!("{root}/gh.git"), "wt"]);
        let wt = format!("{root}/wt");
        git(
            &wt,
            &["remote", "add", "forgejo", &format!("{root}/fj.git")],
        );
        std::fs::create_dir_all(format!("{wt}/.forgejo/workflows")).unwrap();
        std::fs::write(format!("{wt}/.forgejo/workflows/mirror-to-github.yaml"), "").unwrap();
        let put = |body: &str, msg: &str| {
            std::fs::write(format!("{wt}/site.yml"), body).unwrap();
            git(&wt, &["add", "."]);
            git(&wt, &["commit", "-qm", msg]);
        };
        put("a\nb\nc\n", "init");
        git(&wt, &["push", "-q", "forgejo", "HEAD:master"]);
        git(&wt, &["checkout", "-qb", "fix/pxe"]);
        put("pxe\nb\nc\n", "pxe");
        let head = git_out(&wt, &["rev-parse", "HEAD"]).unwrap();
        git(&wt, &["checkout", "-qb", "m", "HEAD~1"]);
        put("a0\nb\nhost\n", "host (#1083)");
        put("pxe\nb\nhost\n", "pxe (#1084)");
        put("2\n", "later (#1090)");
        // The mirror has run too, so origin/master is the same tip.
        git(&wt, &["push", "-q", "forgejo", "m:master"]);
        git(&wt, &["push", "-q", "origin", "m:master"]);
        git(&wt, &["checkout", "-q", "fix/pxe"]);
        for r in ["forgejo", "origin"] {
            git(&wt, &["fetch", "-q", r]);
            git(&wt, &["remote", "set-head", r, "master"]);
        }
        git(
            &wt,
            &["remote", "set-url", "forgejo", "https://fj.example/o/r.git"],
        );
        (wt, head)
    }

    fn health_rules() -> super::super::health::Rules<'static> {
        super::super::health::Rules {
            partial: r"\(named\)$",
            stale_hours: 72.0,
            deploy_probes: "",
        }
    }

    fn bucket_rule() -> super::super::bucket::Rule {
        super::super::bucket::Rule {
            idle_min: 10,
            stale_min: 120,
            hung: "HUNG".into(),
            ended: "ENDED".into(),
            canary: String::new(),
        }
    }

    /// edited_work_blockers for a session in `cwd` that edited `edited`.
    fn edited(p: &Pass, cwd: &str, edited: &str) -> String {
        super::super::stops::edited_work_blockers(
            p,
            &health_rules(),
            &bucket_rule(),
            &super::super::stops::Edits {
                cwd,
                edited,
                sid: "",
                tops: "",
            },
        )
    }

    fn checkout(dir: &str) -> Checkout<'_> {
        Checkout {
            dir,
            edited: "",
            shell: "-",
            chain: "",
            foreign: "",
            own: "",
            tops: "",
        }
    }

    /// git_facts' words, split.
    fn facts_of(p: &Pass, dir: &str) -> Vec<String> {
        git_facts(p, &checkout(dir))
            .split(' ')
            .map(str::to_string)
            .collect()
    }

    #[test]
    fn a_forgejo_canonical_squash_merge_reads_its_merged_pr_from_the_forgejo_store() {
        let s = Scratch::new("gf-fj-squash");
        let (wt, head) = squashed_on_forgejo(&s);
        let (pass_dir, main) = (s.0.join("pass"), s.0.join("main"));
        std::fs::create_dir_all(&pass_dir).unwrap();
        let (cache, main) = (pass_dir.to_str().unwrap(), main.to_str().unwrap());
        let sync = super::super::fills::tests::sync(&s.0, "exit 3");
        let p = Pass {
            main_cache: main,
            lib_dir: lib_dir(),
            ..super::super::fills::tests::pass(cache, &sync)
        };
        super::super::git::tests::seed_forge(cache, &wt, "forgejo fj.example/o/r");
        // The store holds the PR under its Forgejo name only.
        let key = runs::prs_key(&wt, cache).unwrap();
        assert!(key.ends_with("_forgejo"), "{key}");
        std::fs::write(
            &key,
            format!("fix/pxe\t1084\tMERGED\tPASS\t{head}\t-\t2026-11-17T01:01:08Z\n"),
        )
        .unwrap();
        // site.yml differs from the master tip, so ahead alone would call it unlanded.
        let f = facts_of(&p, &wt);
        assert_eq!(f[2..5], ["1", "1084", "MERGED"], "{f:?}");
        assert_eq!(f[6], "1", "{f:?}");
        let elsewhere = s.0.to_str().unwrap();
        assert_eq!(edited(&p, elsewhere, &format!("{wt}/site.yml")), "");
        // NEGATIVE CONTROL: landing on origin, the GitHub mirror, whose PR list lacks #1084, the
        // same tree is unlanded with no PR.
        let fresh = Scratch::new("gf-fj-squash-origin");
        let cache = fresh.0.to_str().unwrap();
        let p = Pass { cache, ..p };
        super::super::git::tests::seed_forge(cache, &wt, "origin");
        std::fs::write(runs::prs_key(&wt, cache).unwrap(), "").unwrap();
        let f = facts_of(&p, &wt);
        assert_eq!(f[2..4], ["1", "-"], "{f:?}");
        let why = edited(&p, elsewhere, &format!("{wt}/site.yml"));
        assert!(why.contains("not on the default branch, no PR"), "{why}");
    }

    /// ar-11559: agent-28 reviewed #6760 at e95d7169ec on its slot branch; the PR took a conflict
    /// fix in lib.rs and squash-merged, and the slot read STALLED "files not on the default branch".
    #[test]
    fn a_review_slot_on_a_squash_merged_pr_is_not_ahead_until_it_has_commits_of_its_own() {
        let s = Scratch::new("gf-review-squash");
        let root = s.0.to_str().unwrap();
        git(root, &["init", "-q", "--bare", "-b", "main", "origin.git"]);
        git(root, &["clone", "-q", &format!("{root}/origin.git"), "wt"]);
        let wt = format!("{root}/wt");
        git(&wt, &["symbolic-ref", "HEAD", "refs/heads/main"]);
        commit(&wt, "a");
        git(&wt, &["push", "-q", "origin", "main"]);
        let put = |body: &str| {
            std::fs::write(format!("{wt}/lib.rs"), body).unwrap();
            git(&wt, &["add", "lib.rs"]);
            git(&wt, &["commit", "-qm", body]);
            git_out(&wt, &["rev-parse", "HEAD"]).unwrap()
        };
        // The PR head the reviewer saw, then the head that merged.
        git(&wt, &["checkout", "-qb", "agent-5"]);
        let reviewed = put("v1");
        let merged = put("v2");
        git(&wt, &["checkout", "-q", "main"]);
        put("v2");
        git(&wt, &["push", "-q", "origin", "main"]);
        git(&wt, &["fetch", "-q", "origin"]);
        git(&wt, &["remote", "set-head", "origin", "main"]);
        git(&wt, &["checkout", "-qb", "agent-28", &reviewed]);
        let (pass_dir, main) = (s.0.join("pass"), s.0.join("main"));
        std::fs::create_dir_all(&pass_dir).unwrap();
        let (cache, main) = (pass_dir.to_str().unwrap(), main.to_str().unwrap());
        let sync = super::super::fills::tests::sync(&s.0, "exit 3");
        let p = Pass {
            main_cache: main,
            lib_dir: lib_dir(),
            ..super::super::fills::tests::pass(cache, &sync)
        };
        let key = runs::prs_key(&wt, cache).unwrap();
        std::fs::write(&key, format!("agent-5\t9\tMERGED\tPASS\t{merged}\t-\n")).unwrap();
        std::fs::write(format!("{key}.bases"), "9\tmain\n").unwrap();
        // lib.rs differs from main, but the merged PR holds HEAD: landed, not ahead with no PR.
        let f = facts_of(&p, &wt);
        assert_eq!(f[2..5], ["1", "9", "MERGED"], "{f:?}");
        assert_eq!(f[6], "1", "{f:?}");
        assert_eq!(edited(&p, root, &format!("{wt}/lib.rs")), "");
        // NEGATIVE CONTROL: a commit of its own is held by no PR, so the slot is ahead again.
        commit(&wt, "mine");
        let f = facts_of(&p, &wt);
        assert_eq!(f[2..4], ["2", "-"], "{f:?}");
        let why = edited(&p, root, &format!("{wt}/mine"));
        assert!(
            why.contains("2 file(s) not on the default branch, no PR"),
            "{why}"
        );
    }

    /// 2026-11 (ar-2606, ar-2518): ucp agent-14 sat on a pin-merge commit off its submodule's
    /// master that the superproject's main pinned, and read STALLED for work that was landed.
    #[test]
    fn a_submodule_is_unlanded_only_off_both_its_default_branch_and_the_pin() {
        let s = Scratch::new("gf-pin");
        let root = s.0.to_str().unwrap();
        for bare in ["sub.git", "super.git"] {
            git(root, &["init", "-q", "--bare", bare]);
        }
        git(root, &["clone", "-q", &format!("{root}/sub.git"), "subw"]);
        let subw = format!("{root}/subw");
        git(&subw, &["commit", "-q", "--allow-empty", "-m", "s0"]);
        git(&subw, &["push", "-q", "origin", "HEAD:master"]);
        git(root, &["clone", "-q", &format!("{root}/super.git"), "wt"]);
        let wt = format!("{root}/wt");
        git(&wt, &["commit", "-q", "--allow-empty", "-m", "init"]);
        let add = ["-c", "protocol.file.allow=always", "submodule", "-q", "add"];
        git(
            &wt,
            &[&add[..], &[&format!("{root}/sub.git"), "External/core"]].concat(),
        );
        git(&wt, &["commit", "-qm", "pin"]);
        git(&wt, &["push", "-q", "origin", "HEAD:main"]);
        let sm = format!("{wt}/External/core");
        // A pin-merge commit off master that the superproject's main pins.
        git(&sm, &["checkout", "-qb", "pin-merge"]);
        commit(&sm, "f");
        git(&wt, &["add", "External/core"]);
        git(&wt, &["commit", "-qm", "pin the pin-merge"]);
        git(&wt, &["push", "-q", "origin", "HEAD:main"]);
        git(&wt, &["fetch", "-q", "origin"]);
        let (pass_dir, main) = (s.0.join("pass"), s.0.join("main"));
        std::fs::create_dir_all(&pass_dir).unwrap();
        let (cache, main) = (pass_dir.to_str().unwrap(), main.to_str().unwrap());
        let sync = super::super::fills::tests::sync(&s.0, "exit 3");
        let p = Pass {
            main_cache: main,
            lib_dir: lib_dir(),
            ..super::super::fills::tests::pass(cache, &sync)
        };
        std::fs::write(runs::prs_key(&sm, cache).unwrap(), "").unwrap();
        let ahead = || facts_of(&p, &sm)[2].clone();
        // HEAD is the pin, so nothing is unlanded, though it is off master.
        assert_eq!(ahead(), "0");
        // The pin clears it, not the push, which leaves the read unchanged (ar-2518).
        git(&sm, &["push", "-q", "origin", "pin-merge"]);
        git(&sm, &["fetch", "-q", "origin"]);
        assert_eq!(edited(&p, &wt, &format!("{sm}/f")), "");
        // A commit past the pin that is on neither branch is unlanded work.
        commit(&sm, "g");
        assert_eq!(ahead(), "1");
        assert_eq!(
            edited(&p, &wt, &format!("{sm}/g")),
            format!("STALLED unlanded work in {sm}: 1 file(s) not on the default branch, no PR")
        );
        // Merged to the submodule's master but not yet pinned: landed.
        git(&sm, &["push", "-q", "origin", "HEAD:master"]);
        git(&sm, &["fetch", "-q", "origin"]);
        assert_eq!(ahead(), "0");
    }

    /// ar-11625: dotfiles-agent-8, behind main, read STALLED on .local/src/target/, which main's
    /// nested .local/src/.gitignore had ignored since #6691 and the branch's tree did not.
    #[test]
    fn a_branch_behind_its_base_is_not_stalled_on_a_path_the_base_now_ignores() {
        let s = Scratch::new("gf-base-ignore");
        let root = s.0.to_str().unwrap();
        git(root, &["init", "-q", "--bare", "o.git"]);
        git(root, &["clone", "-q", &format!("{root}/o.git"), "wt"]);
        let wt = format!("{root}/wt");
        std::fs::create_dir_all(format!("{wt}/src/target")).unwrap();
        commit(&wt, "src/keep");
        git(&wt, &["push", "-q", "origin", "HEAD:main"]);
        std::fs::write(format!("{wt}/src/.gitignore"), "target/\n").unwrap();
        git(&wt, &["add", "src/.gitignore"]);
        git(&wt, &["commit", "-qm", "ignore target"]);
        git(&wt, &["push", "-q", "origin", "HEAD:main"]);
        git(&wt, &["fetch", "-q", "origin"]);
        git(&wt, &["remote", "set-head", "origin", "main"]);
        git(&wt, &["checkout", "-q", "-b", "old", "HEAD~1"]);
        std::fs::write(format!("{wt}/src/target/out"), "out").unwrap();
        std::fs::write(format!("{wt}/stray"), "stray").unwrap();
        let (pass_dir, main) = (s.0.join("pass"), s.0.join("main"));
        std::fs::create_dir_all(&pass_dir).unwrap();
        let (cache, main) = (pass_dir.to_str().unwrap(), main.to_str().unwrap());
        let sync = super::super::fills::tests::sync(&s.0, "exit 3");
        let p = Pass {
            main_cache: main,
            lib_dir: lib_dir(),
            ..super::super::fills::tests::pass(cache, &sync)
        };
        std::fs::write(runs::prs_key(&wt, cache).unwrap(), "").unwrap();
        assert_eq!(edited(&p, root, &format!("{wt}/src/target/out")), "");
        // NEGATIVE CONTROL: an untracked file the base does not ignore is still dirt.
        let why = edited(&p, root, &format!("{wt}/stray"));
        assert!(why.contains("1 dirty file(s) (stray)"), "{why}");
    }

    #[test]
    fn after_slash_drops_the_remote() {
        assert_eq!(after_slash("origin/main"), "main");
        assert_eq!(after_slash("origin/feat/x"), "feat/x");
        assert_eq!(after_slash("main"), "main");
    }
}
