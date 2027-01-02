//! The NIGHTLY, CHECKOUT and SHARED rows of a pass (main_rows, Checkout, shared_rows), which
//! collect builds after the session rows.
//!
//! The NIGHTLY rows are read from the files
//! the pass left in its cache dir: one row per repo whose main read RED or UNKNOWN (`main_<slug>`,
//! health.rs main_health), one per repo with a PR-only workflow no PR can start (`prstuck_<slug>`,
//! health.rs stuck_fill), and one for a run ledger down for every repo (`ledger_down`, runs.rs).
//!
//! A NIGHTLY row's ledger id is `main-<slug>`, so the shepherd escalates a nightly red once per
//! fact, and a red that shrinks as some of its workflows go green is the fact already paged
//! (shepherd marks.rs narrowed_red, ar-10615). Its owners are the live sessions whose merge is a suspect
//! (the pass's `owners`, filed by stops.rs merged_red) and the sessions running a nightly item for
//! that repo (`item_owners`). A red a later run may already have cleared waits for that run until
//! main_health's settle epoch, its wait_until (ar-7198). A PR-only workflow that fails to start on
//! every PR is its own row, id `prstuck-<slug>`, due at once and ownerless: it is no base red, so
//! no session's row reads it as main_red (ar-9632).
//!
//! A repo whose run ledger is down for a cause every repo shares (main_health's `ledger`: a GitHub
//! rate limit, no sync pass) has no row of its own (its sessions' rows keep their last cells): the
//! pass has one row instead, id `main-run-ledger`, naming the cause, a rate limit's reset, and the
//! repos it hides. Its fact leaves the repos out, so a repo joining is not a new fact. Its
//! wait_until is the reset plus the grace minutes, before which the shepherd has nothing due for it
//! (a limit clears itself); past that, or with no reset known, it is due as an ownerless NIGHTLY
//! row is (ar-230: on 2026-10-26 13:32 one rate limit was a CI unreadable row per repo, each one a
//! high page).
//!
//! A CHECKOUT row is one per main checkout off its default branch (gitfacts::off_default_checkouts lists them). The
//! reflog says where to and when, the post-checkout hook's record for this HEAD
//! (`checkout-moves.tsv` in the ledger dir) says who. The row is born escalated: Sentinel's
//! main-checkout-branch watch is the one page, and it trips from an inline probe that needs nothing
//! from the tree this fault may have replaced. Its fact is the HEAD, so a further move is a new one.
//!
//! A SHARED row is one per test that failed on `branches` branches (a detached checkout counts by
//! its worktree) within the last `min` minutes of the test and pool failure ledgers, a branch red
//! on both counted once. No session owns it: fleet-shepherd check finds or files the owner, an item
//! or a quarantine row, the pass tells the owners once (nudged), and only a red no item could be
//! filed for escalates (ar-185, ar-623). Its fact is the episode's first failure, an episode ending
//! at a quiet gap longer than the window, so one more branch is not a new page and the same test
//! red again tomorrow is. Owners are the live sessions in the failing worktrees. A ledger line's
//! fifth column is the failure's fingerprint (a baseline-count test's count delta, say), `-` or
//! none when unknown: a branch counts by its latest one, and a test is shared only when one
//! fingerprint, with the unknown ones, reaches the bar; of two on as many branches, the one
//! that got there first in first-failure order. A different delta on each branch is each
//! branch's own diff, not a shared cause (ar-2448). A test the `own` ERE names fails by design on
//! each branch's own change, so it makes no row (ar-7454).

use agent_core::forge::remote;
use fleet_base::{clock, ere, json};
use std::collections::HashMap;
use std::path::Path;

/// One NIGHTLY row before its ledger cells: `line` prints it with them.
#[derive(Debug, PartialEq)]
pub struct Nightly {
    pub repo: String,
    pub sid: String,
    pub reason: String,
    pub fact: String,
    /// The owner sessions, comma-joined, `-` for none.
    pub owners: String,
    /// The epoch before which the shepherd has nothing due for it, `-` for none.
    pub until: String,
}

impl Nightly {
    /// The row's 44 tab-separated cells, `nudged` and `escalated` from the shepherd ledger for its
    /// fact. Column 44, a session's main_red, is a NIGHTLY row's wait_until (board.rs json_rows).
    pub fn line(&self, nudged: bool, escalated: bool) -> String {
        let (nu, e) = (u8::from(nudged), u8::from(escalated));
        let Nightly {
            repo,
            sid,
            reason,
            fact,
            owners,
            until,
        } = self;
        format!(
            "NIGHTLY\t{repo}\t{sid}\t-\t-\t-\t0\t0\t-\t{nu}\t{reason}\t-\t{e}\t{owners}\t-\t-\t-\t-\t0\t-\t-\t-\t-\t-\t-\t-\t-\t-\t0\t{fact}\t-\t[]\t-\t0\t0\t0\t0\t0\t-\t-\t-\t0\t0\t{until}"
        )
    }
}

/// `<repo slug>\t<session>` per running nightly-green-* or nightly-fix-* item in `qlive` (the
/// pass's live queue lines; the owner and fix items of fix-ci, "A red on main"), its repo its
/// project's checkout (`slug_of`), its session the Claude session it last ran in, else its tmux
/// session. An item with no session recorded owns nothing; one whose session is gone is moved off
/// running by `fleet-dispatch reap`, which each timed dispatch pass runs. Why: 2026-11-15
/// unity-core-playground read owners [] while two nightly-fix items ran, so a covered red read as
/// the human's (ar-2467).
pub fn item_owners(qlive: &str, slug_of: impl Fn(&str) -> Option<String>) -> Vec<String> {
    qlive
        .lines()
        .filter_map(json::parse)
        .filter(|i| {
            i.at("state").as_str() == Some("running")
                && i.at("slug").as_str().is_some_and(|s| {
                    s.starts_with("nightly-green-") || s.starts_with("nightly-fix-")
                })
        })
        .filter_map(|i| {
            let who = i
                .at("sessions")
                .as_str()
                .and_then(|s| s.split(' ').rfind(|w| !w.is_empty()))
                .or_else(|| i.at("session").as_str())
                .filter(|w| !w.is_empty())?;
            let slug = slug_of(i.at("project").as_str().unwrap_or(""))?;
            Some(format!("{slug}\t{who}"))
        })
        .collect()
}

/// The pass files main_rows reads, each from the pass's cache dir.
pub struct Sources {
    /// Each `main_<slug>` file's first line, by slug, in slug order.
    pub mains: Vec<(String, String)>,
    /// Each non-empty `prstuck_<slug>` file's text, by slug, in slug order.
    pub stuck: Vec<(String, String)>,
    /// `<repo slug>\t<session>` lines: the pass's `owners` and the nightly item owners.
    pub owners: Vec<String>,
    /// The first line of `ledger_down`, empty for none.
    pub ledger_down: String,
}

impl Sources {
    /// The `main_<slug>` and `prstuck_<slug>` files of `cache`; a name whose slug is not a repo
    /// slug (pass_fill's half-landed `main_<slug>.<pid>`) is none of them, as in green_mains.
    pub fn read(cache: &Path, owners: Vec<String>) -> Sources {
        let read = |p: &Path| std::fs::read_to_string(p).unwrap_or_default();
        let mut names: Vec<String> = std::fs::read_dir(cache)
            .into_iter()
            .flatten()
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .collect();
        names.sort();
        let of = |prefix: &str| -> Vec<(String, String)> {
            names
                .iter()
                .filter_map(|n| {
                    let slug = n.strip_prefix(prefix)?;
                    let ok = !slug.is_empty()
                        && slug.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
                    ok.then(|| (slug.to_string(), read(&cache.join(n))))
                })
                .collect()
        };
        let first = |t: String| t.lines().next().unwrap_or("").to_string();
        Sources {
            mains: of("main_")
                .into_iter()
                .map(|(s, t)| (s, first(t)))
                .collect(),
            stuck: of("prstuck_")
                .into_iter()
                .filter(|(_, t)| !t.is_empty())
                .collect(),
            owners,
            ledger_down: first(read(&cache.join("ledger_down"))),
        }
    }
}

/// The first line's tab-separated fields as bash's `IFS=$'\t' read -r` splits them: a tab is IFS white
/// space, so empty fields collapse, and the last of `n` takes the rest.
fn fields(line: &str, n: usize) -> Vec<String> {
    let line = line.split('\n').next().unwrap_or("");
    let f: Vec<&str> = line.split('\t').filter(|s| !s.is_empty()).collect();
    (0..n)
        .map(|i| match i + 1 == n {
            true => f.get(i..).map_or(String::new(), |r| r.join("\t")),
            false => f.get(i).copied().unwrap_or("").to_string(),
        })
        .collect()
}

/// The owner sessions of repo `slug`, first seen first over the sorted owner lines, comma-joined;
/// `-` for none. Sorted: row shards append as each row finishes, so a tick's owners keep their order.
fn owners_of(sorted: &[String], slug: &str) -> String {
    let mut seen: Vec<&str> = Vec::new();
    for l in sorted {
        if let Some((s, who)) = l.split_once('\t') {
            let who = who.split('\t').next().unwrap_or("");
            if s == slug && !seen.contains(&who) {
                seen.push(who);
            }
        }
    }
    match seen.is_empty() {
        true => "-".into(),
        false => seen.join(","),
    }
}

/// The reset epoch of a cause that ends `, resets YYYY-MM-DDTHH:MM:SSZ`, with the cause before it.
fn reset_of(cause: &str) -> Option<(&str, i64)> {
    let (head, stamp) = cause.rsplit_once(", resets ")?;
    let b = stamp.as_bytes();
    let shape = b.len() == 20
        && b.iter().enumerate().all(|(i, &c)| match i {
            4 | 7 => c == b'-',
            10 => c == b'T',
            11..=18 => c.is_ascii_digit() || c == b':',
            19 => c == b'Z',
            _ => c.is_ascii_digit(),
        });
    Some((head, clock::iso_epoch(stamp).filter(|_| shape)?))
}

/// A row whose fact is its reason, NIGHTLY-prefixed.
fn row(repo: &str, sid: String, reason: String, owners: String, until: String) -> Nightly {
    Nightly {
        repo: repo.into(),
        sid,
        fact: format!("NIGHTLY {reason}"),
        reason,
        owners,
        until,
    }
}

/// The row of repo `slug`'s `main_<slug>` line: a RED or an UNKNOWN; None for a green main, or
/// for one hidden by a ledger down for every repo, whose repo name goes to `down`.
fn main_row(slug: &str, line: &str, owners: &[String], down: &mut Vec<String>) -> Option<Nightly> {
    let [st, wfs, _, repo, kind, _]: [String; 6] = fields(line, 6).try_into().ok()?;
    let (reason, settle) = match st.as_str() {
        "RED" => (format!("{repo} red: {wfs}"), kind),
        "UNKNOWN" if kind == "ledger" => {
            down.push(repo);
            return None;
        }
        "UNKNOWN" => (
            format!("{repo} main CI unreadable (the run ledger has no fresh sync of it)"),
            String::new(),
        ),
        _ => return None,
    };
    let sid = format!("main-{slug}");
    Some(row(
        &repo,
        sid,
        reason,
        owners_of(owners, slug),
        crate::text::dash(&settle).into(),
    ))
}

/// The row of repo `slug`'s `prstuck_<slug>` lines (`workflow \t newest run \t branches \t repo`).
fn stuck_row(slug: &str, text: &str) -> Nightly {
    let repo = fields(text.lines().next().unwrap_or(""), 4)
        .pop()
        .unwrap_or_default();
    let each: Vec<String> = text
        .lines()
        .map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            let at = |i: usize| f.get(i).copied().unwrap_or("");
            format!("{} ({} branches, newest run {})", at(0), at(2), at(1))
        })
        .collect();
    let reason = format!(
        "{repo} PR-only workflow fails to start on PRs: {}",
        each.join(", ")
    );
    row(
        &repo,
        format!("prstuck-{slug}"),
        reason,
        "-".into(),
        "-".into(),
    )
}

/// Minutes past a GitHub REST reset the run ledger row waits before it is the shepherd's
/// (wait_until): schedules-sync.timer syncs every 10 minutes, so the first pass after the reset
/// needs up to that long to make the ledger fresh again, and a limit that clears itself must not
/// page (ar-230).
const LEDGER_GRACE_MIN: i64 = 15; // mechanism: one schedules-sync period plus a pass

/// The one row of a run ledger down for every repo, naming the repos in `down` it hides.
fn ledger_row(down: &[String], ledger_down: &str) -> Nightly {
    let mut cause = ledger_down
        .strip_prefix("ledger down: ")
        .unwrap_or("")
        .to_string();
    let mut until = "-".to_string();
    if let Some((head, reset)) = reset_of(&cause) {
        cause = format!("{head}, resets {}", clock::local_clock(reset));
        until = (reset + LEDGER_GRACE_MIN * 60).to_string();
    }
    let cause = if cause.is_empty() {
        "no cause given".into()
    } else {
        cause
    };
    let reason = format!("CI run ledger unreadable: {cause}");
    let hides = format!("{reason} (main CI of {} waits on it)", down.join(", "));
    Nightly {
        fact: format!("NIGHTLY {reason}"),
        ..row(
            "run ledger",
            "main-run-ledger".into(),
            hides,
            "-".into(),
            until,
        )
    }
}

/// The pass's NIGHTLY rows: each RED or UNKNOWN main in slug order, each stuck PR-only workflow's
/// repo, then the one run ledger row when a shared cause hid some repos' mains.
pub fn main_rows(s: &Sources) -> Vec<Nightly> {
    let mut owners = s.owners.clone();
    owners.sort();
    let mut down = Vec::new();
    let mut out: Vec<Nightly> = s
        .mains
        .iter()
        .filter_map(|(slug, line)| main_row(slug, line, &owners, &mut down))
        .collect();
    out.extend(s.stuck.iter().map(|(slug, text)| stuck_row(slug, text)));
    if !down.is_empty() {
        out.push(ledger_row(&down, &s.ledger_down));
    }
    out
}

/// One CHECKOUT row: a main checkout (stow's target) off its default branch. The reflog says where
/// to and when, the post-checkout hook's record for this HEAD (`checkout-moves.tsv` in the
/// shepherd ledger dir) says who. The row is born escalated: Sentinel's main-checkout-branch watch
/// is the one page, and it trips from an inline probe that needs nothing from the tree this fault
/// may have replaced. Its fact is the HEAD, so a further move is a new one.
#[derive(Debug, PartialEq)]
pub struct Checkout {
    /// The checkout's path.
    pub dir: String,
    pub head: String,
    /// Its `<remote>/<default branch>` (git.rs default_base).
    pub base: String,
    /// The newest `checkout: moving` reflog entry: its `%gd` (`HEAD@{<epoch>}`) and `%gs`.
    pub moved_at: String,
    pub moved: String,
    /// The branch HEAD is on, empty when detached.
    pub branch: String,
    /// The hook's recorded actor for this HEAD, empty for none.
    pub actor: String,
}

impl Checkout {
    /// The facts of checkout `dir`, read from git and the moves record `moves`.
    pub fn read(dir: &str, base: &super::git::Base, moves: &Path) -> Checkout {
        let git = |args: &[&str]| remote::git(dir, args).unwrap_or_default();
        let head = git(&["rev-parse", "HEAD"]);
        let log = git(&[
            "log",
            "-g",
            "-1",
            "--date=unix",
            "--format=%gd%x09%gs",
            "--grep-reflog=^checkout: moving",
        ]);
        let [moved_at, moved]: [String; 2] = fields(&log, 2).try_into().unwrap_or_default();
        let moves = std::fs::read_to_string(moves).unwrap_or_default();
        Checkout {
            dir: dir.into(),
            base: super::git::default_base(dir, base),
            moved_at,
            moved,
            branch: git(&["symbolic-ref", "-q", "--short", "HEAD"]),
            actor: actor_of(&moves, &head),
            head,
        }
    }

    /// The row's 43 tab-separated cells.
    pub fn line(&self) -> String {
        let name = self.dir.rsplit('/').next().unwrap_or("");
        let short: String = self.head.chars().take(12).collect();
        let mut to = self.branch.clone();
        if to.is_empty() {
            to = match self.moved.rfind(" to ") {
                Some(i) => self.moved[i + 4..].to_string(),
                None => self.moved.clone(),
            };
        }
        if to.is_empty() {
            to.clone_from(&short);
        }
        let at: String = self.moved_at.chars().filter(char::is_ascii_digit).collect();
        let since = at
            .parse::<i64>()
            .map_or_else(|_| "unknown".to_string(), clock::local_hm);
        let actor = match self.actor.as_str() {
            "" => "an unrecorded actor",
            a => a,
        };
        let branch = self.base.split_once('/').map_or(&*self.base, |(_, b)| b);
        let dir = &self.dir;
        let reason = format!(
            "{name} checkout on {to} since {since}, moved by {actor}: stowed scripts run it, git -C {dir} switch {branch}"
        );
        format!(
            "CHECKOUT\t{name}\tcheckout-{name}\t-\t-\t-\t0\t0\t-\t0\t{reason}\t-\t1\t-\t-\t-\t-\t-\t0\t-\t-\t-\t-\t-\t-\t-\t-\t-\t0\tCHECKOUT {name} @{short}\t-\t[]\t-\t0\t0\t0\t0\t0\t-\t-\t-\t0\t0"
        )
    }
}

/// The actor of the last `checkout-moves.tsv` line (`at \t checkout \t head \t actor`) for `head`,
/// empty for none.
fn actor_of(moves: &str, head: &str) -> String {
    moves
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            (f.get(2).copied().unwrap_or("") == head).then(|| f.get(3).copied().unwrap_or(""))
        })
        .next_back()
        .unwrap_or("")
        .to_string()
}

/// What the SHARED rows read: the window's minutes and the branches it takes (collect's
/// SHARED_RED_MIN and SHARED_RED_BRANCHES), FLEET_SHARED_RED_OWN, and the clock.
pub struct SharedCfg<'a> {
    pub min: i64,
    pub branches: usize,
    /// An ERE (bash `=~`) of the tests that fail by design on each branch's own change; empty for none.
    pub own: &'a str,
    pub now: i64,
}

/// One SHARED row before its ledger cells: `line` prints it with them.
#[derive(Debug, PartialEq)]
pub struct Shared {
    pub test: String,
    /// The episode's first failure.
    pub start: i64,
    pub n: usize,
    /// The branches it failed on, `, `-joined, in first-failure order.
    pub keys: String,
    /// The live sessions in the failing worktrees, comma-joined, `-` for none.
    pub owners: String,
    /// `<n>m`, or `<n>h` for whole hours: `SHARED_RED_MIN` as the reason says it.
    pub win: String,
}

impl Shared {
    /// `shared-<test>`, each byte outside `[A-Za-z0-9]` an `_`, as `tr -c 'A-Za-z0-9' _` writes it.
    pub fn sid(&self) -> String {
        let t: String = self
            .test
            .bytes()
            .map(|b| match b.is_ascii_alphanumeric() {
                true => b as char,
                false => '_',
            })
            .collect();
        format!("shared-{t}")
    }

    pub fn fact(&self) -> String {
        format!("SHARED {} @{}", self.test, self.start)
    }

    /// The row's 43 tab-separated cells, `nudged` and `escalated` from the shepherd ledger.
    pub fn line(&self, nudged: bool, escalated: bool) -> String {
        let (nu, e) = (u8::from(nudged), u8::from(escalated));
        let (test, sid, fact, owners) = (&self.test, self.sid(), self.fact(), &self.owners);
        let reason = format!(
            "{test} red on {} branches in {}: {}",
            self.n, self.win, self.keys
        );
        format!(
            "SHARED\t{test}\t{sid}\t-\t-\t-\t0\t0\t-\t{nu}\t{reason}\t-\t{e}\t{owners}\t-\t-\t-\t-\t0\t-\t-\t-\t-\t-\t-\t-\t-\t-\t0\t{fact}\t-\t[]\t-\t0\t0\t0\t0\t0\t-\t-\t-\t0\t0"
        )
    }
}

/// A test's failures within the window on one branch: the worktrees they ran in, first seen first,
/// and the branch's latest fingerprint (empty when unknown).
#[derive(Default)]
struct Branch {
    worktrees: Vec<String>,
    fp: String,
}

/// One test's episode: its first and last failure, and its branches in the window in
/// first-failure order.
#[derive(Default)]
struct Episode {
    start: i64,
    last: Option<i64>,
    branches: Vec<(String, Branch)>,
}

/// The SHARED rows (the module doc says why each rule) from the failure ledgers' texts (`at \t
/// worktree \t branch \t test [\t fingerprint]` lines, the unity test and pool runs) and `cwds`
/// (`worktree \t sid` lines the row shards appended, read sorted so a tick's owners keep their
/// order).
pub fn shared_rows(ledgers: &[String], cwds: &str, cfg: &SharedCfg) -> Vec<Shared> {
    let sids = cwd_sids(cwds);
    let win = match cfg.min % 60 {
        0 => format!("{}h", cfg.min / 60),
        _ => format!("{}m", cfg.min),
    };
    let own = (!cfg.own.is_empty()).then(|| ere::Ere::new(cfg.own));
    let mut out: Vec<Shared> = episodes(ledgers, cfg)
        .into_iter()
        .filter(|(test, _)| !own.as_ref().is_some_and(|re| re.is_match(test)))
        .filter_map(|(test, e)| shared_of(test, &e, &sids, cfg.branches, &win))
        .collect();
    let joined = |s: &Shared| format!("{}\t{}\t{}\t{}\t{}", s.test, s.start, s.n, s.keys, s.owners);
    out.sort_by(|a, b| ere::collate(&joined(a), &joined(b)));
    out
}

/// Each test's episode, in first-failure order, from the ledgers' lines sorted as `sort -k1,1n`
/// sorts them: an episode starts after a quiet gap longer than the window, and only failures in
/// the window add a branch.
fn episodes(ledgers: &[String], cfg: &SharedCfg) -> Vec<(String, Episode)> {
    let w = cfg.min * 60;
    let mut lines: Vec<(i64, &str)> = ledgers
        .iter()
        .flat_map(|t| t.lines())
        .filter_map(|l| {
            let at = l.split('\t').next()?;
            let ok = !at.is_empty() && at.bytes().all(|b| b.is_ascii_digit());
            Some((at.parse::<i64>().ok().filter(|_| ok)?, l))
        })
        .collect();
    lines.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| ere::collate(a.1, b.1)));
    let mut tests: Vec<(String, Episode)> = Vec::new();
    for (at, l) in lines {
        let f: Vec<&str> = l.split('\t').collect();
        let cell = |i: usize| f.get(i).copied().unwrap_or("");
        let t = cell(3);
        if at > cfg.now || t.is_empty() {
            continue;
        }
        let key = match cell(2) {
            "-" | "" => cell(1),
            b => b,
        };
        let e = slot(&mut tests, t);
        if e.last.is_none_or(|last| at - last > w) {
            e.start = at;
        }
        e.last = Some(at);
        if at < cfg.now - w {
            continue;
        }
        let b = slot(&mut e.branches, key);
        if !b.worktrees.iter().any(|x| x == cell(1)) {
            b.worktrees.push(cell(1).to_string());
        }
        b.fp = match cell(4) {
            "-" => String::new(),
            fp => fp.to_string(),
        };
    }
    tests.retain(|(_, e)| !e.branches.is_empty());
    tests
}

/// The value under `key` in an insertion-ordered list, added as its default when absent.
fn slot<'a, T: Default>(list: &'a mut Vec<(String, T)>, key: &str) -> &'a mut T {
    let i = match list.iter().position(|(k, _)| k == key) {
        Some(i) => i,
        None => {
            list.push((key.to_string(), T::default()));
            list.len() - 1
        }
    };
    &mut list[i].1
}

/// The live sessions in each worktree, from `cwds` read sorted.
fn cwd_sids(cwds: &str) -> HashMap<&str, Vec<&str>> {
    let mut cw: Vec<&str> = cwds.lines().collect();
    cw.sort_by(|a, b| ere::collate(a, b));
    let mut sids: HashMap<&str, Vec<&str>> = HashMap::new();
    for l in cw {
        let mut f = l.split('\t');
        let (dir, sid) = (f.next().unwrap_or(""), f.next().unwrap_or(""));
        sids.entry(dir).or_default().extend(sid.split_whitespace());
    }
    sids
}

/// `test`'s SHARED row when the branches of its top fingerprint, with the unknown ones, number
/// `branches` or more.
fn shared_of(
    test: String,
    e: &Episode,
    sids: &HashMap<&str, Vec<&str>>,
    branches: usize,
    win: &str,
) -> Option<Shared> {
    let mut count: HashMap<&str, usize> = HashMap::new();
    let (mut top, mut g) = (0, "");
    for (_, b) in e.branches.iter().filter(|(_, b)| !b.fp.is_empty()) {
        let c = count.entry(&b.fp).or_default();
        *c += 1;
        if *c > top {
            (top, g) = (*c, &b.fp);
        }
    }
    let kept: Vec<&(String, Branch)> = e
        .branches
        .iter()
        .filter(|(_, b)| b.fp.is_empty() || b.fp == g)
        .collect();
    if kept.len() < branches {
        return None;
    }
    let (mut seen, mut owners): (Vec<&str>, Vec<&str>) = (Vec::new(), Vec::new());
    for wt in kept
        .iter()
        .flat_map(|(_, b)| b.worktrees.iter().flat_map(|x| x.split_whitespace()))
    {
        if seen.contains(&wt) {
            continue;
        }
        seen.push(wt);
        for s in sids.get(wt).into_iter().flatten() {
            if !owners.contains(s) {
                owners.push(s);
            }
        }
    }
    let keys: Vec<&str> = kept.iter().map(|(k, _)| k.as_str()).collect();
    Some(Shared {
        test,
        start: e.start,
        n: kept.len(),
        keys: keys.join(", "),
        owners: match owners.is_empty() {
            true => "-".into(),
            false => owners.join(","),
        },
        win: win.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(mains: &[(&str, &str)], owners: &[&str]) -> Sources {
        Sources {
            mains: mains
                .iter()
                .map(|(s, l)| (s.to_string(), l.to_string()))
                .collect(),
            stuck: Vec::new(),
            owners: owners.iter().map(|s| s.to_string()).collect(),
            ledger_down: String::new(),
        }
    }

    #[test]
    fn a_red_main_is_a_row_with_its_settle_and_owners_in_sorted_first_seen_order() {
        let s = src(
            &[
                ("o_r", "RED\tTests @abc (#1)\tabc\tr\t1700\ta.yml\tb.yml\n"),
                ("o_g", "OK"),
            ],
            &["o_r\tsid-b", "o_x\tsid-c", "o_r\tsid-a", "o_r\tsid-b"],
        );
        let rows = main_rows(&s);
        assert_eq!(
            rows,
            [Nightly {
                repo: "r".into(),
                sid: "main-o_r".into(),
                reason: "r red: Tests @abc (#1)".into(),
                fact: "NIGHTLY r red: Tests @abc (#1)".into(),
                owners: "sid-a,sid-b".into(),
                until: "1700".into(),
            }]
        );
        // NEGATIVE CONTROL: a RED with no settle epoch and no owner reads - for both
        let rows = main_rows(&src(&[("o_r", "RED\tTests\tabc\tr")], &[]));
        assert_eq!(
            (rows[0].owners.as_str(), rows[0].until.as_str()),
            ("-", "-")
        );
    }

    #[test]
    fn an_unknown_main_is_unreadable_unless_its_ledger_is_down_for_all() {
        let rows = main_rows(&src(&[("o_u", "UNKNOWN\t-\t-\tu")], &[]));
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].reason,
            "u main CI unreadable (the run ledger has no fresh sync of it)"
        );
        assert_eq!(rows[0].until, "-");
        let mut s = src(
            &[
                ("o_a", "UNKNOWN\t-\t-\ta\tledger"),
                ("o_b", "UNKNOWN\t-\t-\tb\tledger"),
            ],
            &[],
        );
        s.ledger_down = "ledger down: gh rate limit".into();
        let rows = main_rows(&s);
        assert_eq!(rows.len(), 1, "one row for the shared cause, none per repo");
        assert_eq!(rows[0].sid, "main-run-ledger");
        assert_eq!(rows[0].repo, "run ledger");
        assert_eq!(
            rows[0].reason,
            "CI run ledger unreadable: gh rate limit (main CI of a, b waits on it)"
        );
        assert_eq!(
            rows[0].fact,
            "NIGHTLY CI run ledger unreadable: gh rate limit"
        );
        assert_eq!(rows[0].until, "-");
    }

    #[test]
    fn a_rate_limit_with_a_reset_waits_for_it_plus_the_grace() {
        let mut s = src(&[("o_a", "UNKNOWN\t-\t-\ta\tledger")], &[]);
        s.ledger_down = "ledger down: rate limited, resets 2026-10-26T14:00:00Z".into();
        let reset = clock::iso_epoch("2026-10-26T14:00:00Z").unwrap();
        let r = &main_rows(&s)[0];
        assert_eq!(r.until, (reset + 15 * 60).to_string());
        assert_eq!(
            r.fact,
            format!(
                "NIGHTLY CI run ledger unreadable: rate limited, resets {}",
                clock::local_clock(reset)
            )
        );
        // NEGATIVE CONTROL: a cause with no stamp, or none at all, has no wait
        s.ledger_down = "ledger down: rate limited, resets soon".into();
        assert_eq!(main_rows(&s)[0].until, "-");
        s.ledger_down = String::new();
        assert_eq!(
            main_rows(&s)[0].reason,
            "CI run ledger unreadable: no cause given (main CI of a waits on it)"
        );
    }

    #[test]
    fn a_stuck_pr_workflow_is_its_own_ownerless_row() {
        let mut s = src(&[], &["o_r\tsid-a"]);
        s.stuck = vec![("o_r".into(), "Lint\t42\t3\tr\nDocs\t43\t4\tr\n".into())];
        let r = &main_rows(&s)[0];
        assert_eq!(r.sid, "prstuck-o_r");
        assert_eq!(
            r.reason,
            "r PR-only workflow fails to start on PRs: Lint (3 branches, newest run 42), Docs (4 branches, newest run 43)"
        );
        assert_eq!((r.owners.as_str(), r.until.as_str()), ("-", "-"));
    }

    #[test]
    fn the_line_has_the_44_cells_bash_printed() {
        let r = Nightly {
            repo: "r".into(),
            sid: "main-o_r".into(),
            reason: "r red: T".into(),
            fact: "NIGHTLY r red: T".into(),
            owners: "a,b".into(),
            until: "9".into(),
        };
        let l = r.line(true, false);
        let f: Vec<&str> = l.split('\t').collect();
        assert_eq!(f.len(), 44);
        // owners in column 14 and the fact in 30, as json_rows reads them (board.rs)
        assert_eq!(
            (f[0], f[1], f[2], f[9], f[10], f[12], f[13]),
            ("NIGHTLY", "r", "main-o_r", "1", "r red: T", "0", "a,b")
        );
        assert_eq!((f[29], f[31], f[43]), ("NIGHTLY r red: T", "[]", "9"));
    }

    #[test]
    fn only_running_nightly_items_with_a_session_and_a_repo_own() {
        let q = [
            r#"{"state":"running","slug":"nightly-fix-a","project":"p","sessions":"s1  s2 "}"#,
            r#"{"state":"running","slug":"nightly-green-b","project":"p","sessions":"","session":"tmux-b"}"#,
            r#"{"state":"running","slug":"nightly-fix-c","project":"gone","session":"s3"}"#,
            r#"{"state":"queued","slug":"nightly-fix-d","project":"p","session":"s4"}"#,
            r#"{"state":"running","slug":"ar-1","project":"p","session":"s5"}"#,
            r#"{"state":"running","slug":"nightly-fix-e","project":"p"}"#,
            "not json",
        ]
        .join("\n");
        let got = item_owners(&q, |p| (p == "p").then(|| "o_p".to_string()));
        assert_eq!(got, ["o_p\ts2", "o_p\ttmux-b"]);
    }

    #[test]
    fn the_cache_dir_reads_slugs_and_skips_half_landed_and_empty_files() {
        let d = std::env::temp_dir().join(format!("rows-read-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        for (n, t) in [
            ("main_o_b", "OK\n"),
            ("main_o_a", "RED\tT\tx\ta\t-\nmore\n"),
            ("main_o_a.123", "RED\tT\tx\ta\t-\n"),
            ("prstuck_o_a", "W\t1\t2\ta\n"),
            ("prstuck_o_b", ""),
            ("ledger_down", "ledger down: x\nmore\n"),
        ] {
            std::fs::write(d.join(n), t).unwrap();
        }
        let s = Sources::read(&d, Vec::new());
        assert_eq!(
            s.mains,
            [
                ("o_a".to_string(), "RED\tT\tx\ta\t-".to_string()),
                ("o_b".into(), "OK".into())
            ]
        );
        assert_eq!(s.stuck, [("o_a".to_string(), "W\t1\t2\ta\n".to_string())]);
        assert_eq!(s.ledger_down, "ledger down: x");
        std::fs::remove_dir_all(&d).unwrap();
    }

    fn checkout(branch: &str, moved: &str, actor: &str) -> Checkout {
        Checkout {
            dir: "/h/.dotfiles".into(),
            head: "0123456789abcdef".into(),
            base: "origin/main".into(),
            moved_at: String::new(),
            moved: moved.into(),
            branch: branch.into(),
            actor: actor.into(),
        }
    }

    #[test]
    fn a_checkout_row_names_where_it_went_who_moved_it_and_the_switch_back() {
        let l = checkout(
            "",
            "checkout: moving from main to agent-3",
            "agent-3 (pid 9)",
        )
        .line();
        let c: Vec<&str> = l.split('\t').collect();
        assert_eq!(c.len(), 43);
        assert_eq!(&c[..3], ["CHECKOUT", ".dotfiles", "checkout-.dotfiles"]);
        assert_eq!(
            c[10],
            ".dotfiles checkout on agent-3 since unknown, moved by agent-3 (pid 9): stowed scripts run it, git -C /h/.dotfiles switch main"
        );
        assert_eq!(c[12], "1", "born escalated");
        assert_eq!(c[29], "CHECKOUT .dotfiles @0123456789ab");
        // the branch wins over the reflog; a detached HEAD with no reflog is its short hash
        assert!(checkout("feat", "x to y", "")
            .line()
            .contains(" on feat since "));
        assert!(checkout("", "", "")
            .line()
            .contains("on 0123456789ab since unknown, moved by an unrecorded actor:"));
    }

    #[test]
    fn a_checkouts_actor_is_the_last_record_for_its_head() {
        let moves = "1\t/c\tabc\tfirst\n2\t/c\tdef\tother\n3\t/c\tabc\tlast\n";
        assert_eq!(actor_of(moves, "abc"), "last");
        // NEGATIVE CONTROL: a head with no record has no actor
        assert_eq!(actor_of(moves, "zzz"), "");
    }

    fn cfg(own: &str) -> SharedCfg<'_> {
        SharedCfg {
            min: 60,
            branches: 2,
            own,
            now: 10_000,
        }
    }

    #[test]
    fn a_test_red_on_enough_branches_in_the_window_is_one_shared_row_owned_by_their_sessions() {
        let tests = "9000\t/w/a\tb1\tT\n9100\t/w/b\t-\tT\n9200\t/w/a\tb1\tT\n100\t/w/c\tb9\tT\n9300\t/w/c\tb3\tLone\nnot\t/w/a\tb1\tT\n".to_string();
        let cwds = "/w/b\ts2\n/w/a\ts1 s3\n";
        let rows = shared_rows(&[tests], cwds, &cfg(""));
        assert_eq!(rows.len(), 1);
        let r = &rows[0];
        // the episode starts after the quiet gap past the window, not at the old 100
        assert_eq!((r.test.as_str(), r.start, r.n), ("T", 9000, 2));
        assert_eq!(r.keys, "b1, /w/b");
        assert_eq!(r.owners, "s1,s3,s2");
        assert_eq!(r.win, "1h");
        assert_eq!(r.sid(), "shared-T");
        let c: Vec<String> = r.line(true, false).split('\t').map(String::from).collect();
        assert_eq!(c.len(), 43);
        assert_eq!(
            [&c[9], &c[10], &c[12], &c[13], &c[29]],
            [
                "1",
                "T red on 2 branches in 1h: b1, /w/b",
                "0",
                "s1,s3,s2",
                "SHARED T @9000"
            ]
        );
        // NEGATIVE CONTROL: a test the own ERE names makes no row
        assert!(shared_rows(&[rows_src()], cwds, &cfg("^T$")).is_empty());
    }

    fn rows_src() -> String {
        "9000\t/w/a\tb1\tT\n9100\t/w/b\tb2\tT\n".into()
    }

    #[test]
    fn a_shared_red_counts_one_fingerprint_with_the_unknown_ones() {
        let c = cfg("");
        // two branches, two different deltas: each branch's own diff
        let split = "9000\t/w/a\tb1\tT\t+1\n9100\t/w/b\tb2\tT\t+2\n".to_string();
        assert!(shared_rows(&[split], "", &c).is_empty());
        // one delta on two branches plus an unknown one: three, the odd delta left out
        let shared = "9000\t/w/a\tb1\tT\t+1\n9100\t/w/b\tb2\tT\t+2\n9200\t/w/c\tb3\tT\t+2\n9300\t/w/d\tb4\tT\t-\n".to_string();
        let r = shared_rows(&[shared], "", &c);
        assert_eq!(r[0].keys, "b2, b3, b4");
        assert_eq!(r[0].owners, "-");
        // a branch counts by its latest fingerprint, and both ledgers count a branch once
        // a tie goes to the fingerprint that reached the count first
        let tie = "9000\t/w/a\tb1\tT\t+1\n9050\t/w/b\tb2\tT\t+2\n9100\t/w/c\tb3\tT\t+2\n9150\t/w/d\tb4\tT\t+1\n".to_string();
        assert_eq!(shared_rows(&[tie], "", &c)[0].keys, "b2, b3");
        let a = "9000\t/w/a\tb1\tT\t+9\n".to_string();
        let b = "9100\t/w/a\tb1\tT\t+1\n9200\t/w/b\tb2\tT\t+1\n".to_string();
        assert_eq!(shared_rows(&[a, b], "", &c)[0].keys, "b1, b2");
    }

    #[test]
    fn a_window_of_odd_minutes_reads_in_minutes_and_a_test_id_is_made_safe() {
        let c = SharedCfg { min: 90, ..cfg("") };
        let r = shared_rows(&["9000\ta\ta\tN.s/x\n9100\tb\tb\tN.s/x\n".into()], "", &c);
        assert_eq!(
            (r[0].win.as_str(), r[0].sid().as_str()),
            ("90m", "shared-N_s_x")
        );
    }

    #[test]
    fn a_line_splits_on_runs_of_tabs_and_its_last_field_keeps_the_rest() {
        assert_eq!(fields("a\t\tb\tc\td\nnext", 3), ["a", "b", "c\td"]);
        assert_eq!(fields("a", 3), ["a", "", ""]);
    }
}
