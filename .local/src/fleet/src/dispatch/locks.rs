//! What a queue item locks, who holds each lock, and which queued items a pass may start.
//!
//! A lock key is `<project>:<path>` (a file the item's work changes) or one merge's
//! `<project>/deploy-pr-<N>` and `<project>/after-merge`, lowercased. An item holds from its start
//! until reap closes it, so a session that ended unreaped still holds. Work waits only on work that
//! changes the same files by more than a rebase resolves alone (`SMALL`), since that is all two
//! changes need kept apart: held by area, one parked item once held 11 queued items and about 72
//! rows (ar-10103), and held by every file a PR lists, one header line in 366 files held 21.
//!
//! The `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! runnable --want kept|held|holders --active F < queued   kept: the queued items a pass may start; held: those a gate holds back, each with `held: {gate, by}` (live and merge-queue add `say`, the clause held_mark logs); holders: `<slug> TAB <key>` of each lock held
//! pass-queue --want kept|held [--points 1] [--snap 1] [--scratch D] [< active]   runnable over its own reads, the active items on stdin with --snap, rc 1 and a stderr line when either does not read (core.sh runnable_read)

use super::op::{lines, Ops};
use super::sys;
use crate::call::{need, say, Call};
use crate::clock;
use crate::ere::{word_char, Ere};
use crate::json::{self, Value};
use agent_core::store::dispatch_dir;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How long a worktree's file list serves. Nothing announces a file edited in a worktree, so the
/// list is read again on this cadence.
const WT_TTL: Duration = Duration::from_secs(120); // mechanism: a cache age, not a limit on work
/// How long a PR's file list serves: it moves only with a push, and each read is a forge call.
const PR_TTL: Duration = Duration::from_secs(600); // mechanism: a cache age, not a limit on work
/// The most lines a PR may change in a file and leave it unlocked: a one-line header or a two-line
/// doc fix rebases under any other edit, and a pass held 26 of 49 held items on changes this small
/// (21 on #7051's one header line in each of 366 files), while the next smallest held change was 6
/// lines (2026-12-28 23:06, the lease holder). A worktree's diff has no such count: work still being
/// written locks every file it touches.
const SMALL: u64 = 3; // mechanism: what a rebase resolves alone, not a limit on work
/// A list this old is of an item long gone, so a miss removes it.
const LIST_KEEP: Duration = Duration::from_secs(86_400); // mechanism: a cache age, not a limit on work
/// How far a worktree's cut may trail its item's `started:`: a `wt new` typed inside tmux returns
/// before its pane cuts the tree, so a start can be recorded first. DISPATCH_START_WT_S, the longest
/// a local `wt new` may run.
const CUT_TRAILS: i64 = 600; // mechanism: the order of two records; measured: 558 local starts' "wt" step to 2026-12-16: p99 41s, max 316s

/// The title line of the marker reap writes for a red item it holds for its watch (settle.sh
/// watch_wait), and for a partial parked for its final landing (settle.sh PARTIAL_LAND_TITLE).
const WATCH_TITLE: &str = "fix(red): ";
const LAND_TITLE: &str = "chore(land): ";

/// The words of a key: `(. // "" | tostring)` split on whitespace.
pub(super) fn words(it: &Value, key: &str) -> Vec<String> {
    let v = it.at(key);
    if !v.truthy() {
        return vec![];
    }
    v.text().split_whitespace().map(String::from).collect()
}

/// Work of its own in flight: a branch or a PR.
fn in_flight(it: &Value) -> bool {
    ["branch", "pr", "open_pr"]
        .iter()
        .any(|k| !words(it, k).is_empty())
}

fn tagged(it: &Value, tag: &str) -> bool {
    words(it, "tags").iter().any(|t| t == tag)
}

/// The number that leads `s`, when a `-` ends it.
fn lead_number(s: &str) -> Option<&str> {
    let (n, _) = s.split_once('-')?;
    crate::ere::digits(n).then_some(n)
}

/// The keys of an item one merge left (agent-land's `after-deploy-<N>-...` and
/// `after-merge-<sha7>-<N>-...`), None for any other item. They are ordering, not a collision: one
/// merge's steps run one at a time and only once its apply is done, and a project's applies run one
/// at a time, while steps of different merges run at once. One merge's steps can be a migrate then
/// a restart, and a step checks what its apply made live (#6099). Two repos of one project can
/// share a PR number: those merges then wait on each other too.
fn merge_keys(it: &Value) -> Option<Vec<String>> {
    let slug = it.at("slug").as_str()?;
    let project = it.at("project").text().to_ascii_lowercase();
    if let Some(n) = slug.strip_prefix("after-deploy-").and_then(lead_number) {
        return Some(vec![format!("{project}/deploy-pr-{n}")]);
    }
    let (sha, rest) = slug.strip_prefix("after-merge-")?.split_once('-')?;
    let sha7 = sha.len() == 7
        && sha
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    let n = lead_number(rest).filter(|_| sha7)?;
    Some(vec![
        format!("{project}/after-merge"),
        format!("{project}/deploy-pr-{n}"),
    ])
}

/// A character a path token is made of, `/` included.
fn path_char(c: char) -> bool {
    word_char(c) || matches!(c, '.' | '-' | '/')
}

/// Whether a token may start after `prev`: not inside a word, a path or a `~`, `:` prefix.
fn opens(prev: Option<char>) -> bool {
    !prev.is_some_and(|c| path_char(c) || matches!(c, '~' | ':'))
}

/// `text` with each `#tag` at a word's start blanked: the gates `#at/YYYY-MM-DD/HHMM`,
/// `#ask/<id>/<verb>` and `#pr/<owner>/<repo>/<N>` would read as a path of two directories, and two
/// items waiting on one hour would wait on each other (ar-10654).
fn without_tags(text: &str) -> String {
    let (mut out, mut prev, mut in_tag) = (String::new(), None, false);
    for c in text.chars() {
        let tag = !in_tag && c == '#' && opens(prev);
        in_tag = tag || (in_tag && !c.is_whitespace());
        if tag {
            out.push(' ');
        } else if !in_tag {
            out.push(c);
        }
        prev = Some(c);
    }
    out
}

/// The path a run of path characters opens with: `dir/name.ext`, or an extensionless name under two
/// directories or more (`.local/bin/agent-land`). The longest directory part that leaves a name.
fn path_in(run: &str) -> Option<&str> {
    let mut starts = vec![]; // where the name after 1, 2, ... directories starts
    let mut at = 0;
    for seg in run.split_inclusive('/') {
        if !seg.ends_with('/') || seg.len() == 1 {
            break;
        }
        at += seg.len();
        starts.push(at);
    }
    let name_end = |s: usize| {
        let tail = &run[s..];
        let n = tail
            .find(|c: char| !(word_char(c) || c == '-'))
            .unwrap_or(tail.len());
        (n > 0).then_some(s + n)
    };
    let with_ext = starts.iter().rev().find_map(|&s| {
        let end = name_end(s)?;
        let ext = run[end..].strip_prefix('.')?;
        ext.starts_with(|c: char| c.is_ascii_alphabetic()).then(|| {
            let n = ext
                .find(|c: char| !c.is_ascii_alphanumeric())
                .unwrap_or(ext.len());
            end + 1 + n
        })
    });
    let end = with_ext.or_else(|| starts.iter().skip(1).rev().find_map(|&s| name_end(s)))?;
    Some(&run[..end])
}

/// The untagged form of a gate, `at/<date>` or `pr/<owner>/<repo>/<N>`: no path.
fn gate_form(p: &str) -> bool {
    if let Some(day) = p.strip_prefix("at/") {
        return day.get(..10).is_some_and(clock::day_shape);
    }
    let parts: Vec<&str> = p.split('/').collect();
    matches!(parts[..], ["pr", _, _, n] if crate::ere::digits(n))
}

/// The repo paths the item's task and title name (a phase's brief carries its line), sorted: all the files a queued item
/// can be known by before it has changed any. One that names none locks nothing and starts, and git
/// resolves what two edits of one file make at rebase. A path leading with `/` or `~` is outside
/// the repo. A validate item reads a PR and writes none, so it names none: else it waits behind the
/// author's files while the author waits on its verdict (ar-10415, ar-9852).
fn named_paths(it: &Value) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    if tagged(it, "validate") {
        return out;
    }
    for key in ["task", "title"] {
        let v = it.at(key);
        if !v.truthy() {
            continue;
        }
        let text = without_tags(&v.text());
        let (mut rest, mut prev) = (text.as_str(), None);
        while let Some(c) = rest.chars().next() {
            let len = rest.find(|c| !path_char(c)).unwrap_or(rest.len());
            if len == 0 {
                rest = &rest[c.len_utf8()..];
                prev = Some(c);
                continue;
            }
            let (run, after) = rest.split_at(len);
            let path = path_in(run).filter(|p| opens(prev) && !gate_form(p));
            out.extend(path.map(String::from));
            (rest, prev) = (after, run.chars().next_back());
        }
    }
    out
}

/// What the item locks when it starts.
fn lock_keys(it: &Value) -> Vec<String> {
    merge_keys(it).unwrap_or_else(|| {
        let project = it.at("project").text();
        named_paths(it)
            .iter()
            .map(|p| format!("{project}:{p}").to_ascii_lowercase())
            .collect()
    })
}

/// The PRs a partial's `pr:` and `open_pr:` name that `landed_by` does not (agent-land records each
/// landing there): what a parked partial's final landing waits on (adopt.sh partial_waits_on), and what
/// its file locks hold for. The one list every reader of a partial goes by.
pub(super) fn partial_rest(it: &Value) -> Vec<String> {
    let landed: HashSet<String> = words(it, "landed_by")
        .iter()
        .map(|w| {
            w.split_once('=')
                .map_or(w.as_str(), |(_, r)| r)
                .to_ascii_lowercase()
        })
        .collect();
    let mut rest: Vec<String> = vec![];
    for r in words(it, "pr").into_iter().chain(words(it, "open_pr")) {
        if !landed.contains(&r.to_ascii_lowercase()) && !rest.contains(&r) {
            rest.push(r);
        }
    }
    rest
}

#[derive(Clone, Copy, PartialEq)]
enum Mark {
    Watch,
    Land,
}

/// The stuck markers reap wrote, by slug: which wait each names and when it was written.
struct Marks(HashMap<String, (Mark, i64)>);

impl Marks {
    fn load(dir: &Path) -> Marks {
        let files = std::fs::read_dir(dir.join("stuck")).into_iter().flatten();
        Marks(
            files
                .flatten()
                .filter_map(|e| {
                    let text = std::fs::read(e.path()).ok()?;
                    let text = String::from_utf8_lossy(&text);
                    let title = text.lines().nth(1)?;
                    let mark = if title.starts_with(WATCH_TITLE) {
                        Mark::Watch
                    } else if title.starts_with(LAND_TITLE) {
                        Mark::Land
                    } else {
                        return None;
                    };
                    let slug = e.file_name().to_string_lossy().into_owned();
                    Some((slug, (mark, std::fs::metadata(e.path()).ok()?.mtime())))
                })
                .collect(),
        )
    }

    /// A marker of this kind written since the item's `started:`, so a `--repeat` rerun's live
    /// session is not read by an old run's marker.
    fn on(&self, it: &Value, mark: Mark) -> bool {
        let slug = it.at("slug").as_str().unwrap_or_default();
        let started = it
            .at("started")
            .as_str()
            .and_then(|s| clock::from_utc_iso(s).ok())
            .unwrap_or(0);
        self.0
            .get(slug)
            .is_some_and(|(m, at)| *m == mark && *at >= started)
    }

    fn partial(it: &Value) -> bool {
        it.at("partial").text() == "yes"
    }

    /// A partial parked for its final landing: in review under its marker, or past
    /// DISPATCH_ORPHAN_HOURS queued on the ask reap posted, its marker gone (ar-9811).
    fn parked_partial(&self, it: &Value) -> bool {
        Self::partial(it)
            && match it.at("state").as_str() {
                Some("review") => self.on(it, Mark::Land),
                Some("queued") => words(it, "tags").iter().any(|t| t.starts_with("ask:")),
                _ => false,
            }
    }

    /// Whether an active item holds its locks. A queued one holds only with work in flight (with
    /// none, hc-1865 kept hc-1864 off for 11h, ar-8361) and no hold: one parked on an ask, a time or
    /// another item holds nothing, and its landing rebases onto what merged meanwhile (ar-10103).
    /// Nor does a red item in review only for its watch to read OK, every PR of it merged (ar-3447
    /// and ar-4665 held agent-runtime/watch for days, ar-8064), nor a parked partial whose every PR
    /// landed (ucp-4319, ar-9022) or was `closed` unmerged: nothing of it is in flight, and its ask
    /// decides retry or close (ar-9835).
    fn holds(&self, it: &Value, closed: &HashSet<String>) -> bool {
        let state = it.at("state").as_str();
        if state == Some("queued") && !(in_flight(it) && *it.at("hold") == Value::Null) {
            return false;
        }
        if self.parked_partial(it) {
            let named = !words(it, "pr").is_empty() || !words(it, "open_pr").is_empty();
            let settled = partial_rest(it)
                .iter()
                .all(|r| closed.contains(&r.to_ascii_lowercase()));
            return !(named && settled);
        }
        let prs = words(it, "pr").len();
        let landed = prs > 0 && words(it, "merged").len() >= prs;
        !(state == Some("review") && !Self::partial(it) && landed && self.on(it, Mark::Watch))
    }
}

/// The PRs the PR store reads closed unmerged, `owner/repo#n` lowercased. Exit 1 is a repo synced
/// over 30 minutes ago, the rest still printed: a PR it reads closed stays closed. Any other failure
/// reads none closed, so every rest keeps its hold (ar-9835).
fn closed_prs() -> HashSet<String> {
    let r = sys::read(&["schedules-sync", "prs", "all", "--state", "closed"], None);
    let rows = if matches!(r.code, 0 | 1) {
        json::parse(r.out.trim())
    } else {
        None
    };
    rows.iter()
        .flat_map(|v| v.items())
        .map(|p| format!("{}#{}", p.at("repo").text(), p.at("number").text()).to_ascii_lowercase())
        .collect()
}

/// The file lists a pass keeps, so 20 items are no git or forge call each.
///
/// Machine-local, never under `dispatch_dir()`: that store is synced, and worktree names repeat across
/// machines, so two hosts rewriting one list stopped hp-victus's sync on a conflict (ar-11100).
struct Lists(PathBuf);

impl Lists {
    /// The list of `key`, from its file while that is under `ttl` old, else from `read`. A failed
    /// read keeps the last list (touched, so it is not asked again at once), and with none keeps an
    /// empty one: the item holds nothing by it, and git resolves the overlap at rebase.
    fn get(&self, key: &str, ttl: Duration, read: impl FnOnce() -> Option<String>) -> Vec<String> {
        let f = self.0.join(key);
        if since_write(&f).is_none_or(|a| a >= ttl) {
            self.refresh(&f, read());
        }
        let text = std::fs::read(&f).unwrap_or_default();
        String::from_utf8_lossy(&text)
            .lines()
            .filter(|l| !l.is_empty())
            .map(String::from)
            .collect()
    }

    fn refresh(&self, f: &Path, list: Option<String>) {
        let _ = std::fs::create_dir_all(&self.0);
        for e in std::fs::read_dir(&self.0).into_iter().flatten().flatten() {
            if e.path() != f && since_write(&e.path()).is_some_and(|a| a >= LIST_KEEP) {
                let _ = std::fs::remove_file(e.path());
            }
        }
        if let Some(text) = list {
            let mut part = f.as_os_str().to_owned();
            part.push(format!(".{}", std::process::id()));
            if std::fs::write(&part, text).is_ok() {
                let _ = std::fs::rename(&part, f);
            }
        } else if let Ok(kept) = std::fs::File::options().create(true).append(true).open(f) {
            let _ = kept.set_modified(std::time::SystemTime::now());
        }
    }
}

/// How long ago `f` was last written.
fn since_write(f: &Path) -> Option<Duration> {
    let m = std::fs::metadata(f).ok()?.modified().ok()?;
    Some(m.elapsed().unwrap_or_default())
}

/// The paths a worktree differs from its base in (committed, staged, unstaged and new files), where
/// the base is the merge base with origin/HEAD, or origin/main when there is none: what its PR will
/// list.
fn worktree_files(wt: &Path) -> Option<String> {
    let wt = wt.to_string_lossy();
    let git = |args: &[&str]| {
        let mut w = vec!["git", "-C", wt.as_ref()];
        w.extend_from_slice(args);
        let r = sys::read(&w, None);
        r.ok().then_some(r.out)
    };
    let base = git(&["merge-base", "HEAD", "origin/HEAD"])
        .or_else(|| git(&["merge-base", "HEAD", "origin/main"]))?;
    let changed = git(&["diff", "--name-only", "--no-renames", &base])?;
    let new = git(&["ls-files", "--others", "--exclude-standard"])?;
    Some(format!("{changed}\n{new}\n"))
}

fn plain(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// The branches `wt` cuts worktree `name`'s slot on (worktree-repo.sh wt_branch_name). Another
/// slot's, as a PR head checked out here, is none of them.
fn cut_branches(name: &str) -> Ere {
    let slot = name.rsplit_once("-agent-").map_or("", |(_, n)| n);
    Ere::new(&format!("^agent-{slot}-[0-9]{{6}}-[0-9]{{6}}(-[0-9]+)?$"))
}

/// A worktree's HEAD reflog, oldest first, None when it cannot be read. Read as a file: a `git log`
/// per worktree would add about 0.2 s to a pass.
fn head_log(wt: &Path) -> Option<String> {
    let dot = wt.join(".git");
    // a linked worktree's `.git` is a `gitdir:` file, a clone's a directory
    let gitdir = match std::fs::read_to_string(&dot) {
        Ok(file) => wt.join(file.strip_prefix("gitdir:")?.trim()),
        Err(_) => dot,
    };
    std::fs::read_to_string(gitdir.join("logs/HEAD")).ok()
}

/// When a worktree's present occupant got it, from its HEAD reflog: the first entry
/// (`worktree add`), or the last switch to a branch of `cuts` the reflog had not named, which is
/// `wt new` recycling the slot. A switch back to a named branch is the occupant's own.
fn cut_at(reflog: &str, cuts: &Ere) -> Option<i64> {
    let (mut cut, mut named) = (None, HashSet::new());
    for line in reflog.lines() {
        // `<old> <new> <who> <epoch> <zone>`, then a tab and the message; `worktree add`'s has none
        let (entry, what) = line.split_once('\t').unwrap_or((line, ""));
        let at = entry.split_whitespace().rev().nth(1)?.parse().ok()?;
        cut.get_or_insert(at);
        let switch = what.strip_prefix("checkout: moving from ");
        if let Some((from, to)) = switch.and_then(|s| s.split_once(" to ")) {
            named.insert(from);
            if named.insert(to) && cuts.is_match(to) {
                cut = Some(at);
            }
        }
    }
    cut
}

/// The item's own worktree under `root`, with its session name and when it was cut. None: the item
/// is on another host than `me`, or `wt` cut that name's tree anew after the item started. Names
/// repeat across hosts and slots are reused, so a name alone names another item's tree (ar-11165).
fn own_worktree(it: &Value, root: &Path, me: &str) -> Option<(String, PathBuf, i64)> {
    let host = super::key_text(it, "host");
    if !host.is_empty() && host != me {
        return None;
    }
    let session = super::key_text(it, "session");
    let name = session.split_once(':').map_or(&*session, |(_, n)| n);
    if !plain(name) {
        return None;
    }
    let wt = root.join(name);
    let started = clock::from_utc_iso(it.at("started").as_str()?).ok()?;
    let cut = cut_at(&head_log(&wt)?, &cut_branches(name))?;
    (cut <= started + CUT_TRAILS).then(|| (name.to_string(), wt, cut))
}

/// The PRs an item has open: each `open_pr:`, and each `pr:` until a merge is recorded, but for
/// those a partial already landed.
fn open_prs(it: &Value) -> Vec<String> {
    let mut refs = partial_rest(it);
    if !words(it, "merged").is_empty() {
        let open = words(it, "open_pr");
        refs.retain(|r| open.contains(r));
    }
    refs
}

/// The files of the item's own worktree diff, none when that worktree is not here.
fn worktree_list(it: &Value, lists: &Lists, root: &Path, me: &str) -> Vec<String> {
    let Some((name, wt, cut)) = own_worktree(it, root, me) else {
        return vec![];
    };
    // the cut is in the key: a list of the slot's last occupant is never this one's
    lists.get(&format!("wt-{name}-{cut}"), WT_TTL, || worktree_files(&wt))
}

/// The repo paths an active item locks: those its open PRs change by more than `SMALL` lines and
/// its worktree's diff, read both, since a session can open a PR from another repo's checkout and a
/// worktree can hold edits no push has sent. The paths its task names count only while those files
/// are not known: it is not in review and has no PR open, or a PR's list could not be read (an open
/// PR changes a file, so an empty list is a failed read). A task also names files it never edits,
/// and 8 of 15 false waits were on one of those (ar-11164).
fn item_files(it: &Value, lists: &Lists, root: &Path, me: &str) -> BTreeSet<String> {
    let prs = open_prs(it);
    let mut unknown = prs.is_empty() && it.at("state").as_str() != Some("review");
    let mut files = BTreeSet::from_iter(worktree_list(it, lists, root, me));
    for r in &prs {
        let list = if agent_core::forge::pr_ref(r) {
            let (repo, n) = sys::split_ref(r);
            let key = format!("prl-{}_{n}", repo.replace('/', "_"));
            lists.get(&key, PR_TTL, || {
                let got = sys::forge_pr(&["files", "--lines", repo, n], false);
                got.ok().then_some(got.out)
            })
        } else {
            vec![]
        };
        unknown |= list.is_empty();
        files.extend(list.iter().filter_map(|l| locked(l)).map(String::from));
    }
    if unknown {
        files.extend(named_paths(it));
    }
    files
}

/// The path of one `<lines> TAB <path>` line of a PR's list when its change is worth a lock: more
/// than `SMALL` lines, or no count (a binary file, or a rename or mode change at 0 lines).
fn locked(line: &str) -> Option<&str> {
    let (count, path) = line.split_once('\t').unwrap_or(("-", line));
    let lines = count.parse::<u64>().ok().filter(|&n| n > 0);
    lines.is_none_or(|n| n > SMALL).then_some(path)
}

/// Each lock an active item holds, as (slug, key).
pub(super) fn holders(active: &[Value]) -> Vec<(String, String)> {
    let dir = dispatch_dir();
    let marks = Marks::load(&dir);
    let lists = Lists(Path::new(&super::worker::state_dir()).join("lock-files"));
    let root = agent_core::session::home().join(".worktrees");
    let me = crate::hosts::this_host();
    // The PR store is read only while a parked partial still waits on a PR: about 0.2 s beside
    // agent-queue list's 0.5 s (2026-12-16).
    let waits = active
        .iter()
        .any(|it| marks.parked_partial(it) && !partial_rest(it).is_empty());
    let closed = if waits { closed_prs() } else { HashSet::new() };
    let mut out = vec![];
    for it in active.iter().filter(|it| marks.holds(it, &closed)) {
        let keys = merge_keys(it).unwrap_or_else(|| {
            let project = it.at("project").text();
            item_files(it, &lists, &root, &me)
                .iter()
                .map(|f| format!("{project}:{f}").to_ascii_lowercase())
                .collect()
        });
        let slug = it.at("slug").text();
        out.extend(keys.into_iter().map(|k| (slug.clone(), k)));
    }
    out
}

/// The queued items a pass may start, and those it holds back with why.
#[derive(Default)]
pub(super) struct Runnable {
    pub kept: Vec<Value>,
    pub held: Vec<Value>,
}

/// Split the `queued` items nothing in the queue holds, each with `t`, the epoch it became runnable.
///
/// Held on gate `live`: a requeue keeps its `sessions:`, and a pass started a second session on an
/// item whose first sat idle (ar-8533). Held on gate `files`: an item that names a path another
/// holds, and of several queued ones naming one path all but the first in queue order (the start
/// order), since 9 dispatch fixes ran at once on 2026-12-14. One with work in flight is never held,
/// nor a red, so work that waits on its fix is never stuck behind it. Held on gate `merge-queue`, a red
/// too: a lander for which `queued_pr` names its PR in its merge queue (queued::held), since the queue
/// merges it with no session. A job is no session: it takes
/// no run unit, start_jobs starts it, and neither list has it.
pub(super) fn split(
    queued: &[Value],
    holders: &[(String, String)],
    live: &HashSet<String>,
    mut queued_pr: impl FnMut(&Value) -> Option<String>,
) -> Runnable {
    let mut taken: HashMap<String, String> = holders
        .iter()
        .map(|(slug, key)| (key.clone(), slug.clone()))
        .collect();
    let mut out = Runnable::default();
    for it in queued {
        if *it.at("hold") != Value::Null || it.at("mode").as_str() == Some("job") {
            continue;
        }
        let slug = it.at("slug").text();
        let mut row = it.clone();
        let text = |s: &str| Value::Str(s.to_string());
        let mut held = run_held(it, live, &mut queued_pr);
        if held.is_none() && !in_flight(it) && !tagged(it, "red") {
            let keys = lock_keys(it);
            let other = |k: &&String| taken.get(*k).is_some_and(|by| *by != slug);
            if let Some(k) = keys.iter().find(other) {
                held = Some(vec![
                    ("gate", text("files")),
                    ("by", text(&taken[k])),
                    ("lock", text(k)),
                ]);
            } else {
                taken.extend(keys.into_iter().map(|k| (k, slug.clone())));
            }
        }
        let list = match held {
            Some(why) => {
                row.put("held", Value::obj(why));
                &mut out.held
            }
            None => &mut out.kept,
        };
        let t = it
            .at("queued")
            .as_str()
            .and_then(|s| clock::from_utc_iso(s).ok());
        row.put("t", t.map_or(Value::Null, |t| Value::Num(t as f64)));
        list.push(row);
    }
    out
}

/// The gates ahead of the file locks, as `held:` fields: `live` while a session of the item's own is live,
/// else `merge-queue` when `queued_pr` names its PR in its merge queue. `say` is the clause held_mark logs.
fn run_held(
    it: &Value,
    live: &HashSet<String>,
    queued_pr: &mut impl FnMut(&Value) -> Option<String>,
) -> Option<Vec<(&'static str, Value)>> {
    let sid = words(it, "sessions").into_iter().find(|s| live.contains(s));
    let (gate, by, say) = match sid {
        Some(sid) => ("live", sid.clone(), format!("session {sid} is still live")),
        None => {
            let pr = queued_pr(it)?;
            let say = format!("PR {pr} is in its merge queue");
            ("merge-queue", pr, say)
        }
    };
    Some(vec![
        ("gate", Value::Str(gate.to_string())),
        ("by", Value::Str(by)),
        ("say", Value::Str(say)),
    ])
}

/// `split` over what this machine reads now: the active items' locks and its live Claude sessions, with
/// `queued_pr` as the merge-queue gate (a pass's pick reads queued::held, once a pass; a count such as stats
/// passes one that holds nothing, so a poll makes no forge call). A failed read is refused, never taken for none live.
pub(super) fn read(
    queued: &[Value],
    active: &[Value],
    queued_pr: impl FnMut(&Value) -> Option<String>,
) -> Result<Runnable, String> {
    let live = agent_core::live::rows()
        .map_err(|e| format!("this machine's live sessions do not read ({e})"))?;
    let live = agent_core::live::ids(&live).into_iter().collect();
    Ok(split(queued, &holders(active), &live, queued_pr))
}

fn runnable_op(c: &Call) -> Result<i32, String> {
    let want = need(c, "--want")?;
    let active = json::slurp(
        &c.read_file("active items", need(c, "--active")?)?,
        "--active",
    )?;
    if want == "holders" {
        let held = holders(&active);
        return lines(held.iter().map(|(s, k)| format!("{s}\t{k}")).collect());
    }
    let queued = json::slurp(&c.stdin_text()?, "stdin")?;
    pick(want, &queued, &active, "")
}

/// The rows of `want` (kept or held) over this machine's reads: rc 1 and a stderr line when they do not read.
/// `scratch` is the pass's dir, where the merge-queue gate keeps its one read.
fn pick(want: &str, queued: &[Value], active: &[Value], scratch: &str) -> Result<i32, String> {
    let in_queue = super::queued::held(scratch, queued);
    let r = match read(queued, active, |it| {
        in_queue.get(&it.at("slug").text()).cloned()
    }) {
        Ok(r) => r,
        Err(why) => {
            say(sys::TOOL, &why);
            return Ok(1);
        }
    };
    let rows = match want {
        "kept" => r.kept,
        "held" => r.held,
        w => return Err(format!("runnable: --want {w} is not kept, held or holders")),
    };
    lines(rows.iter().map(Value::to_json).collect())
}

/// `pass-queue`: `runnable` with its own reads, the queued list (`--points` joins each row's points) and the
/// active items (`--active F` when the caller holds a snapshot of them, else the scratch dir's one read).
fn pass_queue_op(c: &Call) -> Result<i32, String> {
    let want = need(c, "--want")?;
    let mut list = vec!["list", "--json"];
    list.extend(c.flag("--points").map(|_| "--points"));
    list.extend(["--state", "queued"]);
    let r = sys::queue_read(&list);
    let queued = match json::slurp(&r.out, "agent-queue list")
        .ok()
        .filter(|_| r.ok())
    {
        Some(q) => q,
        None => {
            say(sys::TOOL, "runnable: agent-queue list failed");
            return Ok(1);
        }
    };
    let active = match c.flag("--snap").filter(|v| !v.is_empty()) {
        Some(_) => json::slurp(&c.stdin_text()?, "stdin").ok(),
        None => {
            let (rc, text) = super::snap::active(c.flag("--scratch").unwrap_or(""));
            json::slurp(&text, "active items").ok().filter(|_| rc == 0)
        }
    };
    let Some(active) = active else {
        say(
            sys::TOOL,
            "runnable: lock_holders could not read the active items",
        );
        return Ok(1);
    };
    pick(want, &queued, &active, c.flag("--scratch").unwrap_or(""))
}

pub(crate) const OPS: &Ops = &[
    ("runnable", &["--want", "--active"], 0, runnable_op),
    (
        "pass-queue",
        &["--want", "--points", "--snap", "--scratch"],
        0,
        pass_queue_op,
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn item(text: &str) -> Value {
        json::parse(text).unwrap()
    }

    fn named(task: &str) -> Vec<String> {
        let it = Value::obj(vec![("task", Value::Str(task.into()))]);
        named_paths(&it).into_iter().collect()
    }

    #[test]
    fn a_path_is_named_by_its_extension_or_by_two_directories() {
        assert_eq!(
            named("fix lib/a.sh, and .local/bin/agent-land."),
            [".local/bin/agent-land", "lib/a.sh"]
        );
        assert_eq!(named("a/b/c.d/e/f"), ["a/b/c.d"]);
        assert_eq!(named("x/y.tar.gz (z/w.rs)"), ["x/y.tar", "z/w.rs"]);
        assert_eq!(named("a/b.c/ next"), ["a/b.c"]);
        assert_eq!(named("a/b/c/ next"), ["a/b/c"]);
        // NEGATIVE CONTROLS: one directory with no extension, a path outside the repo, a url
        assert!(named("read/write and /etc/a/b.conf ~/x/y.sh https://h.io/a/b.html").is_empty());
    }

    #[test]
    fn a_gate_is_no_path_tagged_or_not() {
        assert!(named("#at/2026-12-19/0900 #ask/abc/yes/x #pr/o/r/12").is_empty());
        assert!(named("at/2026-12-19/0900 pr/o/r/12").is_empty());
        // NEGATIVE CONTROL: a real directory of a gate's name is still a path
        assert_eq!(
            named("ask/after/x.md #at/2026-12-19/0900 b/c.md"),
            ["ask/after/x.md", "b/c.md"]
        );
    }

    #[test]
    fn a_merge_step_locks_its_merge_and_an_apply_the_project_too() {
        let keys = |s: &str| {
            lock_keys(&item(&format!(
                r#"{{"slug":"{s}","project":"P","task":"a/b.c"}}"#
            )))
        };
        assert_eq!(keys("after-deploy-12-restart"), ["p/deploy-pr-12"]);
        assert_eq!(
            keys("after-merge-0a1b2c3-12-x"),
            ["p/after-merge", "p/deploy-pr-12"]
        );
        assert_eq!(keys("after-merge-0a1b2-12-x"), ["p:a/b.c"]);
        assert!(lock_keys(&item(
            r#"{"slug":"v","project":"p","task":"a/b.c","tags":"x validate"}"#
        ))
        .is_empty());
    }

    #[test]
    fn a_partial_waits_on_the_prs_no_landing_records() {
        let it = item(r#"{"pr":"O/r#1 o/r#2","open_pr":"o/r#2 o/r#3","landed_by":"s=o/r#1"}"#);
        assert_eq!(partial_rest(&it), ["o/r#2", "o/r#3"]);
    }

    #[test]
    fn a_marker_frees_only_the_run_it_was_written_for() {
        let at = clock::from_utc_iso("2026-12-01T00:00:00Z").unwrap();
        let marks = Marks(HashMap::from([
            ("w".to_string(), (Mark::Watch, at)),
            ("l".to_string(), (Mark::Land, at)),
        ]));
        let none = HashSet::new();
        let holds = |t: &str| marks.holds(&item(t), &none);
        assert!(!holds(
            r#"{"slug":"w","state":"review","pr":"o/r#1","merged":"abc","started":"2026-11-30T00:00:00Z"}"#
        ));
        assert!(holds(
            r#"{"slug":"w","state":"review","pr":"o/r#1","merged":"abc","started":"2026-12-02T00:00:00Z"}"#
        ));
        assert!(holds(
            r#"{"slug":"w","state":"review","pr":"o/r#1 o/r#2","merged":"abc"}"#
        ));
        assert!(!holds(
            r#"{"slug":"l","state":"review","partial":"yes","pr":"o/r#1","landed_by":"x=o/r#1"}"#
        ));
        let open = r#"{"slug":"l","state":"review","partial":"yes","pr":"o/r#1"}"#;
        assert!(holds(open));
        assert!(!marks.holds(&item(open), &HashSet::from(["o/r#1".to_string()])));
        // a queued item holds only with work in flight and no gate of its own
        assert!(holds(
            r#"{"slug":"q","state":"queued","pr":"o/r#1","hold":null}"#
        ));
        assert!(!holds(
            r#"{"slug":"q","state":"queued","pr":"o/r#1","hold":"after:x"}"#
        ));
        assert!(!holds(r#"{"slug":"q","state":"queued","hold":null}"#));
    }

    #[test]
    fn of_two_items_on_one_path_the_first_starts_and_a_red_never_waits() {
        let q: Vec<Value> = [
            r#"{"slug":"a","project":"p","task":"fix x/a.sh","queued":"2026-12-01T00:00:00Z"}"#,
            r#"{"slug":"b","project":"p","task":"fix x/a.sh"}"#,
            r#"{"slug":"c","project":"p","task":"fix x/held.sh"}"#,
            r#"{"slug":"d","project":"p","task":"fix x/held.sh","tags":"red"}"#,
            r#"{"slug":"e","project":"p","task":"fix x/held.sh","open_pr":"o/r#1"}"#,
            r#"{"slug":"f","project":"p","sessions":"s0 s1"}"#,
            r#"{"slug":"g","project":"p","hold":"at:x"}"#,
            r#"{"slug":"h","project":"p","mode":"job"}"#,
            r#"{"slug":"i","project":"p","pr":"o/r#7","pr_owner":"land","task":"fix x/i.sh"}"#,
            r#"{"slug":"j","project":"p","task":"fix x/i.sh"}"#,
        ]
        .map(item)
        .into();
        let r = split(
            &q,
            &[("z".into(), "p:x/held.sh".into())],
            &HashSet::from(["s1".to_string()]),
            |it| (it.at("slug").text() == "i").then(|| "o/r#7".into()),
        );
        let slugs = |v: &[Value]| v.iter().map(|i| i.at("slug").text()).collect::<String>();
        assert_eq!(
            slugs(&r.kept),
            "adej",
            "a lander held for its queue takes no file lock"
        );
        assert_eq!(r.kept[0].at("t"), &Value::Num(1_796_083_200.0));
        let why: Vec<String> = r.held.iter().map(|i| i.at("held").to_json()).collect();
        assert_eq!(
            why,
            [
                r#"{"gate":"files","by":"a","lock":"p:x/a.sh"}"#,
                r#"{"gate":"files","by":"z","lock":"p:x/held.sh"}"#,
                r#"{"gate":"live","by":"s1","say":"session s1 is still live"}"#,
                r#"{"gate":"merge-queue","by":"o/r#7","say":"PR o/r#7 is in its merge queue"}"#,
            ]
        );
    }

    /// git with a test identity, the reflog entries it writes dated `at`.
    fn git(dir: &Path, at: &str, args: &[&str]) {
        let mut cmd = std::process::Command::new("git");
        cmd.arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .env("GIT_COMMITTER_DATE", at);
        let o = crate::output(&mut cmd).unwrap();
        assert!(o.status.success(), "git {args:?}");
    }

    #[test]
    fn only_an_items_own_worktree_is_read_never_a_namesakes() {
        let dir = std::env::temp_dir().join(format!("locks-own-{}", std::process::id()));
        let (origin, root) = (dir.join("origin"), dir.join("worktrees"));
        std::fs::create_dir_all(&origin).unwrap();
        std::fs::create_dir_all(&root).unwrap();
        let cut = "2026-12-01T00:00:00Z";
        git(&origin, cut, &["init", "-q", "-b", "main"]);
        git(
            &origin,
            cut,
            &["commit", "-q", "--allow-empty", "-m", "base"],
        );
        let wt = root.join("repo-agent-1");
        git(
            &root,
            cut,
            &["clone", "-q", "../origin", wt.to_str().unwrap()],
        );
        std::fs::write(wt.join("a.sh"), "x").unwrap();
        let lists = Lists(dir.join("lists"));
        let files = |host: &str, started: &str| {
            let it = item(&format!(
                r#"{{"session":"lab:repo-agent-1","host":"{host}","started":"{started}"}}"#
            ));
            Vec::from_iter(item_files(&it, &lists, &root, "me"))
        };
        let after = "2026-12-02T00:00:00Z";
        assert_eq!(files("me", after), ["a.sh"]);
        assert_eq!(files("", after), ["a.sh"]);
        assert!(files("other", after).is_empty());
        // Started before this tree was cut: the slot's earlier occupant.
        assert!(files("me", "2026-11-30T00:00:00Z").is_empty());
        // A start recorded just ahead of its cut is still the tree's own.
        assert_eq!(files("me", "2026-11-30T23:55:00Z"), ["a.sh"]);

        // wt recycles the slot: the item that held it reads it no more.
        git(
            &wt,
            "2026-12-03T00:00:00Z",
            &["switch", "-q", "-c", "agent-1-261203-000000"],
        );
        assert!(files("me", after).is_empty());
        assert_eq!(files("me", "2026-12-03T00:00:00Z"), ["a.sh"]);
        // The occupant's own branches, and its switch back, are no cut.
        let later = "2026-12-05T00:00:00Z";
        git(&wt, later, &["switch", "-q", "-c", "fix/x"]);
        git(&wt, later, &["switch", "-q", "agent-1-261203-000000"]);
        // another slot's branch, as a PR head checked out here
        git(&wt, later, &["switch", "-q", "-c", "agent-3-261205-000000"]);
        assert_eq!(files("me", "2026-12-03T00:00:00Z"), ["a.sh"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_wt_branch_is_told_from_one_an_agent_cuts() {
        // wt's own naming, so a new format there fails here
        let lib = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tmux/lib/worktree-repo.sh");
        let mut cmd = std::process::Command::new("bash");
        cmd.args([
            "-c",
            "so_forge_remote() { return 1; }; . \"$1\"; wt_branch_name . 7",
        ])
        .arg("_")
        .arg(lib);
        let named = String::from_utf8(crate::output(&mut cmd).unwrap().stdout).unwrap();
        let cuts = cut_branches("repo-agent-7");
        assert!(cuts.is_match(named.trim()), "{named:?}");
        assert!(cuts.is_match("agent-7-261201-094841-2"));
        for b in [
            "main",
            "fix/x",
            "agent-queue-cancel-quote",
            "agent-7-2-3",
            "agent-4-261201-094841",
        ] {
            assert!(!cuts.is_match(b), "{b}");
        }
        // a tree that is no numbered slot is never recycled
        assert!(!cut_branches("repo-fix").is_match(named.trim()));
    }

    #[test]
    fn a_review_or_pr_open_item_locks_its_prs_files_and_no_path_its_task_only_names() {
        let dir = std::env::temp_dir().join(format!("locks-pr-{}", std::process::id()));
        let lists = Lists(dir.clone());
        let hour = Duration::from_secs(3600);
        // the PR's list as a pass kept it, so no forge is asked
        lists.get("prl-o_r_1", hour, || Some("40\tx/a.rs\n".into()));
        lists.get("prl-o_r_2", hour, || None);
        let files = |head: &str| {
            let it = item(&format!(r#"{{"task":"fix x/b.rs",{head}}}"#));
            Vec::from_iter(item_files(&it, &lists, Path::new("/nonexistent"), "me"))
        };
        assert_eq!(files(r#""state":"review","pr":"o/r#1""#), ["x/a.rs"]);
        assert_eq!(files(r#""state":"running","open_pr":"o/r#1""#), ["x/a.rs"]);
        assert!(files(r#""state":"review""#).is_empty());
        // NEGATIVE CONTROLS: with no PR open, a running item locks what its task names, a partial
        // whose first PR merged among them
        assert_eq!(files(r#""state":"running""#), ["x/b.rs"]);
        assert_eq!(
            files(r#""state":"running","pr":"o/r#1","merged":"abc""#),
            ["x/b.rs"]
        );
        // a PR whose list cannot be read leaves the task's paths standing, and a landed one is not open
        assert_eq!(files(r#""state":"review","pr":"o/r#2""#), ["x/b.rs"]);
        assert_eq!(
            files(r#""state":"review","pr":"o/r#1 o/r#2","landed_by":"s=o/r#2""#),
            ["x/a.rs"]
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_sweep_of_one_line_a_file_holds_no_queued_item_and_a_rewrite_still_does() {
        let dir = std::env::temp_dir().join(format!("locks-sweep-{}", std::process::id()));
        let lists = Lists(dir.clone());
        let hour = Duration::from_secs(3600);
        // #7051: one header line added to each of 366 bash files
        let sweep: String = (0..366).map(|i| format!("1\tx/f{i}.sh\n")).collect();
        lists.get("prl-o_r_1", hour, || Some(sweep));
        lists.get("prl-o_r_2", hour, || {
            Some("120\tx/f7.sh\n2\tx/doc.md\n".into())
        });
        lists.get("prl-o_r_3", hour, || {
            Some("-\tx/logo.png\n0\tx/moved.sh\n".into())
        });
        let holds = |slug: &str, pr: &str| {
            let it = item(&format!(
                r#"{{"slug":"{slug}","project":"p","state":"review","pr":"{pr}","task":"sweep"}}"#
            ));
            let files = item_files(&it, &lists, Path::new("/nonexistent"), "me");
            Vec::from_iter(
                files
                    .into_iter()
                    .map(|f| (slug.to_string(), format!("p:{f}"))),
            )
        };
        let queued: Vec<Value> = [
            "x/f7.sh",
            "x/f300.sh",
            "x/doc.md",
            "x/logo.png",
            "x/moved.sh",
        ]
        .map(|f| {
            item(&format!(
                r#"{{"slug":"q-{f}","project":"p","task":"fix {f}"}}"#
            ))
        })
        .into();
        let none = HashSet::new();
        let sweep = holds("sweep", "o/r#1");
        assert!(sweep.is_empty(), "{sweep:?}");
        let r = split(&queued, &sweep, &none, |_| None);
        assert_eq!((r.kept.len(), r.held.len()), (5, 0));
        // NEGATIVE CONTROL: a PR that rewrites x/f7.sh still holds the item naming it, its two-line
        // doc fix does not; a binary file and a 0-line change have no count, so they lock
        let r = split(&queued, &holds("rewrite", "o/r#2"), &none, |_| None);
        let why: Vec<String> = r.held.iter().map(|i| i.at("held").to_json()).collect();
        assert_eq!(
            why,
            [r#"{"gate":"files","by":"rewrite","lock":"p:x/f7.sh"}"#]
        );
        let held = split(&queued, &holds("bin", "o/r#3"), &none, |_| None).held;
        assert_eq!(held.len(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_list_is_read_once_for_its_ttl_and_a_failed_read_keeps_the_last() {
        let dir = std::env::temp_dir().join(format!("locks-{}", std::process::id()));
        let l = Lists(dir.clone());
        let hour = Duration::from_secs(3600);
        assert_eq!(l.get("k", hour, || Some("a\n\nb\n".into())), ["a", "b"]);
        assert_eq!(l.get("k", hour, || panic!("served")), ["a", "b"]);
        assert_eq!(l.get("k", Duration::ZERO, || None), ["a", "b"]);
        assert!(l.get("none", hour, || None).is_empty());
        assert!(l
            .get("none", hour, || panic!("the miss is kept"))
            .is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
