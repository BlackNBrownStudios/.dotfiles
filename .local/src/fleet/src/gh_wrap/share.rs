//! The shared answer (ar-13295): a caller that polls sets GH_SHARE_S=<n>, and a read whose answer another process
//! fetched up to n seconds ago gets that one, with no request. 1247 of the overlay gate's 1956 artifact reads on
//! 2026-12-31 from 21:00 to 22:00 asked what another landing had asked inside the last 30 seconds, and GitHub's
//! secondary limit counts each request, a 304 too, so an ETag would not have helped.
//!
//! GH_CALLS_DIR/shared holds one file a question, keyed by the arguments and the repo they name, its mtime the time the
//! fetch began. A question's lock lets one process fetch while the rest wait for its answer. GH_SHARE_S=0 takes no
//! older answer and leaves its own, for a caller about to act on what it reads. Only an answer that succeeded is kept,
//! and a caller that sets nothing neither takes nor leaves one.

use std::fs::File;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::is_read;
use super::route::named_repo;

/// The variable a caller sets to share: the oldest answer it takes, in seconds.
pub(crate) const SHARE_ENV: &str = "GH_SHARE_S";
/// The oldest answer a caller that reads once, or waits by poll_gap, takes. One that polls faster, or acts on what it
/// reads, names its own.
pub(crate) const POLL_SHARE_S: u64 = 45; // mechanism: under poll_gap's first 60 s, so a poller never reads its own last answer
/// The oldest answer taken to a question whose answer never changes, like the workflow file of a run.
pub(crate) const FIXED_SHARE_S: u64 = 86_400; // mechanism: the day the wrapper's sweep keeps an answer
/// How long a caller waits for the process already asking its question before it asks itself.
const SHARE_LOCK_S: u64 = 60; // mechanism: half the overlay gate's 120 s CI_TIMEOUT, so a hung fetch leaves its waiters time for their own

/// A question this process is to fetch: where its answer goes, and its lock, held until the process exits.
pub(super) struct Slot {
    file: PathBuf,
    asked: SystemTime,
    _lock: Option<File>,
}

/// What GH_SHARE_S gives a call.
pub(super) enum Look {
    /// Not a call that shares.
    Off,
    /// Another process's answer, young enough.
    Hit(Vec<u8>),
    /// None young enough: fetch it, and keep it in the slot.
    Miss(Slot),
}

/// The answer to ARGS under DIR at most MAX_AGE old, or the slot to fetch it into.
pub(super) fn look(dir: &Path, args: &[String], max_age: Option<i64>) -> Look {
    let Some(max_age) = max_age.and_then(|s| u64::try_from(s).ok()) else {
        return Look::Off;
    };
    let Some(key) = key(args) else {
        return Look::Off;
    };
    let dir = dir.join("shared");
    let _ = std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir);
    let file = dir.join(&key);
    let (asked, max_age) = (SystemTime::now(), Duration::from_secs(max_age));
    if let Some(out) = young(&file, asked, max_age) {
        return Look::Hit(out);
    }
    let lock = lock(&dir.join(format!("{key}.lock")));
    // The process that held the lock has just answered this.
    match young(&file, asked, max_age) {
        Some(out) => Look::Hit(out),
        None => Look::Miss(Slot {
            file,
            asked: SystemTime::now(),
            _lock: lock,
        }),
    }
}

impl Slot {
    /// Keeps OUT, the answer.
    pub(super) fn keep(&self, out: &[u8]) {
        // lossy: an answer that cannot be written is only not shared; stderr here is gh's.
        let _ = agent_core::files::replace_stamped(&self.file, out, self.asked);
    }
}

/// The question's file name, or None for a call that is never shared: a write, one that streams or writes files, and
/// one that names no repo, whose answer depends on the directory it runs in.
fn key(args: &[String]) -> Option<String> {
    let streams = |a: &String| {
        matches!(
            a.as_str(),
            "--watch" | "--web" | "-w" | "--log" | "--log-failed"
        )
    };
    if !is_read(args) || crate::nth(args, 1) == "download" || args.iter().any(streams) {
        return None;
    }
    let repo = named_repo(args).filter(|r| !r.is_empty())?;
    let asks = format!("{repo}\0{}", args.join("\0"));
    Some(fleet_base::sha256::hex(asks.as_bytes()))
}

/// FILE's answer when its fetch began at most MAX_AGE before ASKED.
fn young(file: &Path, asked: SystemTime, max_age: Duration) -> Option<Vec<u8>> {
    let at = std::fs::metadata(file).ok()?.modified().ok()?;
    (at + max_age >= asked && !max_age.is_zero()).then(|| std::fs::read(file).ok())?
}

/// The question's lock, or None when it cannot be had in SHARE_LOCK_S: the caller then asks for itself.
fn lock(path: &Path) -> Option<File> {
    let f = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .ok()?;
    agent_core::files::flock_within(f, agent_core::files::Mode::Exclusive, SHARE_LOCK_S)
        .ok()
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn only_a_read_that_names_its_repo_has_a_key_and_each_question_its_own() {
        let runs = key(&v("api repos/acme/x/actions/runs")).expect("a read");
        assert_eq!(
            key(&v("api repos/acme/x/actions/runs")).as_ref(),
            Some(&runs)
        );
        assert_ne!(key(&v("api repos/acme/x/actions/runs --jq .a")), Some(runs));
        for never in [
            "api -X POST repos/acme/x/dispatches",
            "pr merge 5 -R acme/x",
            "run download 5 -R acme/x",
            "run view 5 -R acme/x --log",
            "pr checks 5 -R acme/x --watch",
        ] {
            assert_eq!(key(&v(never)), None, "{never}");
        }
    }

    #[test]
    fn an_answer_is_taken_up_to_its_age_and_never_by_a_caller_that_asks_for_a_fresh_one() {
        let d = agent_core::files::private_temp_dir("gh-share").expect("a temp dir");
        let (f, t) = (d.join("a"), SystemTime::now());
        let at = |s: u64| t + Duration::from_secs(s);
        let age = Duration::from_secs;
        assert_eq!(young(&f, t, age(30)), None);
        agent_core::files::replace_stamped(&f, b"x", t).expect("an answer");
        assert_eq!(young(&f, at(30), age(30)).as_deref(), Some(&b"x"[..]));
        assert_eq!(young(&f, at(31), age(30)), None);
        assert_eq!(young(&f, t, age(0)), None);
        std::fs::remove_dir_all(&d).expect("the temp dir goes");
    }
}
