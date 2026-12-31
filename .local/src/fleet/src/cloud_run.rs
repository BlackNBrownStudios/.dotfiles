//! `claude-cloud-run <slug> <owner/repo> <brief>`: run a queue item as a Claude cloud session, and hold the pane
//! until that session's PR exists.
//!
//! `claude --cloud` creates a session on Anthropic's VM (no compute charge, it draws on the plan) and has no stop
//! or list API. The session's PR is the only signal it gives, so after the create this polls the PR store
//! (schedules-sync prs, its `items` field names each PR's `Item:` lines) for that PR, records it on the item, and
//! parks the item in `review` for the merge (fleet-dispatch reap closes it on merge proof, as a night item).
//! CLOUD_TIMEOUT_MIN flags a session that opened no PR: this exits 1, reap reads that as failed, and the cloud
//! session itself keeps running. A create that fails also exits 1, at once.

use fleet_base::json::Value;
use std::os::unix::fs::OpenOptionsExt;
use std::process::{Command, Stdio};

const TOOL: &str = "claude-cloud-run";
const USAGE: &str = "usage: claude-cloud-run <slug> <owner/repo> <brief>";
/// Minutes a hand run's session gets to open its PR before the run is failed; dispatch passes its own
/// CLOUD_TIMEOUT_MIN on every launch (dispatch/gateway.rs).
const TIMEOUT_MIN: &str = "180"; // mechanism: a hand run's bound, the bash tool's default carried unchanged
/// No event says a cloud session opened a PR, so this is the one poll, bounded by the timeout above.
const POLL_SEC: &str = "120"; // mechanism: a poll, since no event says a cloud session opened a PR
/// The first characters of a failing store's answer said once a poll.
const SAY_MAX: usize = 200; // limit(size): one readable stderr line
const URL_HEAD: &str = "https://claude.ai/code/";

/// `schedules-sync prs <args>`: its exit and its stdout, or on failure its stderr when it wrote one.
fn pr_store(args: &[&str]) -> (i32, String) {
    let o = fleet_base::output(
        Command::new(crate::schedules::program())
            .arg("prs")
            .args(args)
            .stdin(Stdio::null()),
    );
    match o {
        Ok(o) => {
            let rc = fleet_base::rc_of(o.status);
            let said = if rc != 0 && !o.stderr.is_empty() {
                o.stderr
            } else {
                o.stdout
            };
            (rc, String::from_utf8_lossy(&said).into())
        }
        Err(e) => (127, e.to_string()),
    }
}

/// The store's answer's first PR created at or after `started` whose `Item:` lines name `slug` exactly, so "a-b"
/// never takes the PR of "a-b-c" and an older PR of a re-queued slug is not taken for this session's.
pub fn pick(prs: &Value, slug: &str, started: &str) -> Option<String> {
    prs.items()
        .iter()
        .find(|p| {
            p.str_at("created_at") >= started
                && p.at("items")
                    .items()
                    .iter()
                    .any(|i| i.as_str() == Some(slug))
        })
        .map(|p| p.at("number").text())
        .filter(|n| !n.is_empty())
}

/// The first session URL in `text`: `https://claude.ai/code/` then `session_` or `cse_` and its id.
pub fn session_url(text: &str) -> Option<String> {
    let mut rest = text;
    while let Some(at) = rest.find(URL_HEAD) {
        let tail = &rest[at + URL_HEAD.len()..];
        for kind in ["session_", "cse_"] {
            if let Some(id) = tail.strip_prefix(kind) {
                let n = id
                    .find(|c: char| !c.is_ascii_alphanumeric())
                    .unwrap_or(id.len());
                if n > 0 {
                    return Some(format!("{URL_HEAD}{kind}{}", &id[..n]));
                }
            }
        }
        rest = tail;
    }
    None
}

/// `agent-queue <args>`, its output dropped; whether it exited 0.
fn queue(args: &[&str], proven: bool) -> bool {
    let mut c = Command::new("agent-queue");
    c.args(args).stdin(Stdio::null()).stdout(Stdio::null());
    if proven {
        c.env("AQ_PR_PROVEN", "1");
    }
    fleet_base::status(&mut c).is_ok_and(|s| s.success())
}

fn note(slug: &str, words: &str) {
    queue(&["set", slug, &format!("note={words}")], false);
}

/// A whole number from `name`, else its default.
fn number(name: &str, default: &str) -> Result<u64, i32> {
    let v = fleet_base::var_or(name, default);
    v.parse()
        .map_err(|_| fleet_base::die(TOOL, &format!("{name}='{v}' is not a whole number")))
}

/// The create, in this pane's tty as it is for a person: script(1) keeps the tty and a transcript to read the
/// session URL from. Its exit and that transcript.
fn create(claude: &str, brief: &str) -> (i32, String) {
    let rc_of =
        |r: std::io::Result<std::process::ExitStatus>| r.map(fleet_base::rc_of).unwrap_or(127);
    if fleet_base::which("script").is_none() {
        eprintln!("{TOOL}: no script(1); the session URL is not recorded");
        return (
            rc_of(fleet_base::status(
                Command::new(claude).args(["--cloud", brief]),
            )),
            String::new(),
        );
    }
    // Made here, mode 0600 and never an existing path, as mktemp makes it: script(1) follows a link planted at a
    // guessable name.
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    let log = std::env::temp_dir().join(format!("{TOOL}.{}.{nanos}", std::process::id()));
    let made = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&log);
    if let Err(e) = made {
        eprintln!("{TOOL}: cannot make the transcript {}: {e}", log.display());
        return (1, String::new());
    }
    let line = [claude, "--cloud", brief].map(fleet_base::quoted).join(" ");
    let rc = rc_of(fleet_base::status(
        Command::new("script").arg("-qefc").arg(&line).arg(&log),
    ));
    let text = std::fs::read(&log)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let _ = std::fs::remove_file(&log);
    (rc, text)
}

/// Polls the PR store until a PR carrying `Item: <slug>` appears, or the timeout passes (noted on the item).
fn await_pr(
    slug: &str,
    repo: &str,
    started: &str,
    url: Option<&str>,
    timeout_min: u64,
    poll: u64,
) -> Option<String> {
    let deadline = fleet_base::clock::now() + (timeout_min * 60) as i64;
    loop {
        // The store lags a new PR by up to its sync pass; a stale or failing store reads as no PR yet, said once a poll.
        let (rc, out) = pr_store(&[repo, "--state", "all", "--since", started]);
        if rc == 0 {
            if let Some(n) = fleet_base::json::parse(&out).and_then(|v| pick(&v, slug, started)) {
                return Some(n);
            }
        } else {
            let said: String = out.trim_end_matches('\n').chars().take(SAY_MAX).collect();
            eprintln!("{TOOL}: the PR store cannot answer for {repo}: {said}");
        }
        if fleet_base::clock::now() >= deadline {
            let shown = url.unwrap_or("unknown");
            note(
                slug,
                &format!("cloud session {shown} opened no PR in {timeout_min} min"),
            );
            eprintln!("{TOOL}: no PR after {timeout_min} min");
            return None;
        }
        std::thread::sleep(std::time::Duration::from_secs(poll));
    }
}

pub fn main(args: &[String]) -> i32 {
    let [slug, repo, brief] = args else {
        return fleet_base::die(TOOL, USAGE);
    };
    if [slug, repo, brief].iter().any(|a| a.is_empty()) {
        return fleet_base::die(TOOL, USAGE);
    }
    let (timeout_min, poll) = match (
        number("CLOUD_TIMEOUT_MIN", TIMEOUT_MIN),
        number("CLOUD_POLL_SEC", POLL_SEC),
    ) {
        (Ok(t), Ok(p)) => (t, p),
        (Err(rc), _) | (_, Err(rc)) => return rc,
    };
    // The store lists only the repos `schedules-sync repos` syncs; for any other the poll below could never see the PR.
    if pr_store(&[repo, "--state", "open"]).0 == crate::schedules::EX_UNLISTED {
        eprintln!("{TOOL}: {repo} is not a repo the PR store syncs (schedules-sync repos); no session was created");
        return 2;
    }
    let started = fleet_base::clock::utc_z(fleet_base::clock::now());
    let (rc, transcript) = create(&fleet_base::var_or("CLAUDE_BIN", "claude"), brief);
    if rc != 0 {
        note(slug, &format!("cloud session create failed (exit {rc})"));
        eprintln!("{TOOL}: claude --cloud exited {rc}; no session was created");
        return 1;
    }
    let url = session_url(&transcript);
    if let Some(u) = &url {
        note(slug, &format!("cloud session {u}"));
    }
    let shown = url.as_deref().unwrap_or("no session URL");
    println!("{TOOL}: {shown}; waiting for the PR with the line \"Item: {slug}\" in {repo}");

    let Some(pr) = await_pr(slug, repo, &started, url.as_deref(), timeout_min, poll) else {
        return 1;
    };
    // AQ_PR_PROVEN: the PR store is the forge's own list, and the PR was picked by its Item: line (agent-queue set's
    // PR check, src/queue/setlink.rs Forge::known).
    if !(queue(&["set", slug, &format!("pr={repo}#{pr}")], true)
        && queue(&["move", slug, "review"], false))
    {
        eprintln!("{TOOL}: could not record PR {repo}#{pr} on {slug}");
        return 1;
    }
    println!("{TOOL}: {repo}#{pr} is open; {slug} waits for its merge");
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_exact_slug_since_the_start() {
        let v = fleet_base::json::parse(
            r#"[{"number": 31, "created_at": "2999-01-01T00:00:00Z", "items": ["a-b-c"]},
                {"number": 20, "created_at": "2000-01-01T00:00:00Z", "items": ["a-b"]},
                {"number": 30, "created_at": "2999-01-01T00:00:00Z", "items": ["x", "a-b"]}]"#,
        )
        .unwrap();
        assert_eq!(
            pick(&v, "a-b", "2026-01-01T00:00:00Z").as_deref(),
            Some("30")
        );
        assert_eq!(pick(&v, "zz", "2026-01-01T00:00:00Z"), None);
    }

    #[test]
    fn reads_the_first_session_url() {
        let t = "x https://claude.ai/code/other https://claude.ai/code/cse_Ab9.\r\nhttps://claude.ai/code/session_2";
        assert_eq!(
            session_url(t).as_deref(),
            Some("https://claude.ai/code/cse_Ab9")
        );
        assert_eq!(session_url("none"), None);
    }
}
