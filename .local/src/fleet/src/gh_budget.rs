//! What is left of a GitHub budget, read from the headers of a call that spends it, for the gh wrapper's reserve
//! check and rate wait, `gh-app status` and fleet-assess. Never from `rate_limit`: that endpoint reads another
//! counter. On 2026-12-31 it said 4362 calls left while a repo read's headers said 1392 (ar-13294), and 3901 while
//! every read on the App's token was refused (ar-13215).

use fleet_base::clock::now_f64;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::Path;
use std::process::{Command, Stdio};

/// The read that shows the user's core budget: every repo's reads spend the one counter, and GitHub's own demo repo is
/// public and its branch never moves, so a repeat read by ETag is always free.
pub(crate) const USER_READ: &str = "repos/octocat/Hello-World/git/ref/heads/master";

/// A budget: the calls left of `limit`, and the epoch it refills.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Left {
    pub(crate) left: i64,
    pub(crate) limit: i64,
    pub(crate) reset: i64,
}

/// A header's value in what `gh api -i` or `curl -i` printed, the body never read.
fn header<'a>(out: &'a str, name: &str) -> Option<&'a str> {
    out.lines()
        .take_while(|l| !l.trim().is_empty())
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.trim())
}

/// The budget in a reply's headers, when they are for bucket `bkt`.
pub(crate) fn served(out: &str, bkt: &str) -> Option<Left> {
    let n = |name: &str| header(out, name).and_then(crate::count);
    if header(out, "x-ratelimit-resource") != Some(bkt) {
        return None;
    }
    Some(Left {
        left: n("x-ratelimit-remaining")?,
        limit: n("x-ratelimit-limit")?,
        reset: n("x-ratelimit-reset")?,
    })
}

/// `gh api <args>` by the real gh, in at most 5 seconds.
pub(crate) fn api(real: &str, args: &[&str]) -> Command {
    let mut c = Command::new("timeout");
    c.args(["5", real, "api"])
        .args(args)
        .env("GH_WRAPPED", "1")
        .env("GH_REAL", real)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    c
}

/// The shared reading in `dir`: the budget, None when it could not be read, its epoch, and the read's ETag.
fn kept(dir: &Path) -> (Option<Left>, i64, String) {
    let text = crate::read_text(dir.join("budget")).unwrap_or_default();
    let w: Vec<String> = text.split_whitespace().map(String::from).collect();
    let n = |i: usize| crate::count(crate::nth(&w, i));
    let left = n(0)
        .zip(n(1))
        .zip(n(3))
        .map(|((left, reset), limit)| Left { left, limit, reset });
    (left, n(2).unwrap_or(0), crate::nth(&w, 4).into())
}

/// The user's core budget, one reading shared by every process (`<dir>/budget`, "<left> <reset> <read at> <limit>
/// <etag>"): one older than `stale_s` is renewed by whoever gets the lock first, the rest use the old one. The
/// renewal sends the last ETag, so it costs no call: a 304 is free and carries the headers. A failed renewal
/// stores "- -", so a dead network is retried once per stale window, not once per call.
pub(crate) fn user_left(real: &str, dir: &Path, stale_s: i64) -> Option<Left> {
    let (left, at, etag) = kept(dir);
    let t = now_f64() as i64;
    // one stamped ahead of the clock is stale too: the clock was set back since
    if (0..stale_s).contains(&(t - at)) {
        return left;
    }
    // lossy: with no directory the lock fails too, and the old reading stands.
    let _ = std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir);
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .mode(0o600)
        .open(dir.join("budget.lock"));
    // held until the renewal is written: whoever else is stale meanwhile reads the old one
    let Some(held) = lock.ok().filter(|l| l.try_lock().is_ok()) else {
        return left;
    };
    let seen = format!("If-None-Match: {etag}");
    let mut args = vec!["-i", USER_READ];
    if !etag.is_empty() {
        args.extend(["-H", seen.as_str()]);
    }
    // the user's own login, whatever token this process was given; gh exits 1 on a 304 and on a spent budget's 403
    let (_, out) = fleet_base::code_and_out(
        api(real, &args)
            .env_remove("GH_TOKEN")
            .env_remove("GITHUB_TOKEN"),
    );
    let left = served(&out, "core");
    let etag = header(&out, "etag").unwrap_or(&etag);
    let line = match &left {
        Some(l) => format!("{} {} {t} {} {etag}\n", l.left, l.reset, l.limit),
        None => format!("- - {t} - {etag}\n"),
    };
    // lossy: a lost reading only means the next call asks again.
    let _ = agent_core::files::replace_private(&dir.join("budget"), line.as_bytes());
    // By name, not by the drop: a child another thread has forked and not yet exec'd holds a copy of the descriptor,
    // and only an unlock frees the lock for every copy. lossy: the drop is then the release.
    let _ = held.unlock();
    left
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::calls::Script;

    fn reply(status: &str, bkt: &str, left: i64) -> String {
        format!("HTTP/2.0 {status}\r\nEtag: W/\"abc\"\r\nX-Ratelimit-Limit: 5000\r\nX-Ratelimit-Remaining: {left}\r\nX-Ratelimit-Reset: 1798781198\r\nX-Ratelimit-Resource: {bkt}\r\n\r\n{{}}")
    }

    #[test]
    fn the_served_headers_give_what_is_left_of_their_own_bucket_only() {
        let want = Left {
            left: 0,
            limit: 5000,
            reset: 1798781198,
        };
        let out = reply("403 Forbidden", "core", 0);
        assert_eq!(served(&out, "core"), Some(want));
        assert_eq!(served(&out, "graphql"), None);
        // the body is not a header, and a reply with no headers says nothing
        let body = "HTTP/2.0 200 OK\r\n\r\nx-ratelimit-resource: core";
        assert_eq!(served(body, "core"), None);
        assert_eq!(served("", "core"), None);
    }

    #[test]
    fn a_renewal_sends_the_last_etag_and_reads_the_304_and_a_fresh_reading_is_reused() {
        let d = agent_core::files::private_temp_dir("gh-budget").unwrap();
        let s = Script::new();
        s.clock(1_798_780_000);
        s.on(
            "If-None-Match: W/\"abc\"",
            1,
            &reply("304 Not Modified", "core", 1392),
            "",
        )
        .ok("api -i repos/", &reply("200 OK", "core", 1393));
        let left = |stale: i64| user_left("/real/gh", &d, stale).map(|l| l.left);
        assert_eq!(left(30), Some(1393));
        assert_eq!(left(30), Some(1393));
        assert_eq!(s.count("api -i"), 1);
        assert_eq!(left(0), Some(1392));
        assert_eq!(s.count("If-None-Match"), 1);
        drop(s);
        let s = Script::new();
        s.clock(1_798_770_000)
            .ok("api -i", &reply("200 OK", "core", 1391));
        assert_eq!(left(30), Some(1391), "a reading from ahead of the clock");
        drop(s);
        // NEGATIVE CONTROL: a reply with no headers is no reading, and the ETag outlives it
        let s = Script::new();
        s.clock(1_798_780_100).on("api -i", 1, "", "");
        assert_eq!(left(0), None);
        assert_eq!(left(30), None);
        assert_eq!(s.count("If-None-Match: W/\"abc\""), 1);
        drop(s);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
