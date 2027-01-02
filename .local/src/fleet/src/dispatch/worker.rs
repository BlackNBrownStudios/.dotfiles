//! The verb a fleet worker answers for the dispatching machine, native (P221): `kit`, run by
//! fleet-dispatch's front before the bash entry loads, with the workflow scope of this machine's gh
//! token, which a placement here reads too (route.rs). They read no conf: a worker carries no private
//! overlay, so every setting is an environment variable with the mechanism default it had in the entry.

use crate::child::{self, Opt};
use fleet_base::call::say;
use fleet_base::clock;
use std::path::Path;

use super::sys::TOOL;
use crate::sandbox::on_path;
const EX_CONFIG: i32 = 78; // mechanism: sysexits EX_CONFIG, the code a verb refuses with when it cannot find its checkout

pub(super) fn state_dir() -> String {
    crate::env_set("FLEET_DISPATCH_STATE").unwrap_or_else(|| {
        let home = agent_core::paths::home_or_empty_string();
        format!("{home}/.local/state/agentctl/dispatch")
    })
}

// ---- workflow_scope_held ----

/// Whether this machine's gh token holds the `workflow` scope (X-OAuth-Scopes of `gh api -i user`),
/// which a push of a branch that changes .github/workflows needs. A token that sends no scope list
/// (fine-grained, app) reads as none. One gh call is spent a DISPATCH_WORKFLOW_SCOPE_TTL_S, on the
/// human's REST budget (api-clients.md): the answer is kept in WORKFLOW_SCOPE_FILE as
/// "<epoch> yes|no", and a gh call that fails or outlasts DISPATCH_WORKFLOW_SCOPE_GH_S (no network,
/// a spent budget) keeps the last one, or none, and is tried again after
/// DISPATCH_WORKFLOW_SCOPE_RETRY_S. Deleting the file re-reads it on the next call.
pub fn workflow_scope_held() -> bool {
    let ttl = crate::env_i64("DISPATCH_WORKFLOW_SCOPE_TTL_S", 21600); // mechanism: how long a host's read of its gh token's workflow scope holds: one gh call each, on the human's REST budget
    let retry = crate::env_i64("DISPATCH_WORKFLOW_SCOPE_RETRY_S", 600); // mechanism: how soon after a failed gh call it asks again
    let gh_s = crate::env_i64("DISPATCH_WORKFLOW_SCOPE_GH_S", 20); // mechanism: how long it waits on its gh call before it counts as failed (a kit probe and a pass wait on it)
    let file = crate::env_set("WORKFLOW_SCOPE_FILE")
        .unwrap_or_else(|| format!("{}/gh-workflow-scope", state_dir()));
    // unreadable and unmovable: asked afresh and never written, so a failed gh call cannot write "no" over it
    let read = crate::store::read_or_set_aside(Path::new(&file));
    let kept = read.as_deref().unwrap_or_default();
    let mut f = kept.split_whitespace();
    let (at, was) = (
        f.next().and_then(|a| a.parse::<i64>().ok()),
        f.next() == Some("yes"),
    );
    let now = clock::now();
    if at.is_some_and(|t| now - t < ttl) {
        return was;
    }
    let r = child::run(
        &["timeout", &gh_s.to_string(), "gh", "api", "-i", "user"],
        &Opt::quiet(),
    );
    // a failed call keeps the last answer and is tried again in RETRY_S, not every call
    let (at, held) = if r.ok() {
        (now, scopes_hold_workflow(&r.out))
    } else {
        (now - ttl + retry, was)
    };
    if read.is_none() {
        return held;
    }
    if let Some(dir) = Path::new(&file).parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    // lossy: a kept answer; a lost one only asks gh again on the next call
    let _ = std::fs::write(&file, format!("{at} {}\n", if held { "yes" } else { "no" }));
    held
}

/// The first `X-OAuth-Scopes:` header of `gh api -i` lists `workflow`.
fn scopes_hold_workflow(out: &str) -> bool {
    out.lines()
        .map(|l| l.trim_end_matches('\r'))
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.eq_ignore_ascii_case("x-oauth-scopes").then_some(v)
        })
        .is_some_and(|v| v.replace(' ', "").split(',').any(|s| s == "workflow"))
}

// ---- kit ----

/// `fleet-dispatch kit`: one line, space-separated: each launcher this machine runs a fleet session
/// on (claude when it is on PATH and fleet-node finds every Claude account signed in, codex,
/// opencode, agy, and claude-lazer when its key is readable), srt when srt can hold a run here (`srt_refusal`), and ghwf when its gh
/// token holds the workflow scope. probe_hosts and start --host ask it on each worker, so a worker
/// takes an item on the harness it has, and a sandboxed start only where srt is.
pub fn kit(_: &[String]) -> i32 {
    let local = match fleet_base::checkout::local() {
        Ok(l) => l,
        Err(e) => {
            say(TOOL, &e);
            return EX_CONFIG;
        }
    };
    let mut kit: Vec<&str> = Vec::new();
    let node = local.join("bin/fleet-node");
    if on_path("claude")
        && child::run(
            &[&node.to_string_lossy(), "ready", "claude"],
            &Opt::silent(),
        )
        .ok()
    {
        kit.push("claude");
    }
    for t in ["codex", "opencode", "agy"] {
        if on_path(t) {
            kit.push(t);
        }
    }
    let lazer_key = crate::env_set("CLAUDE_LAZER_KEY").unwrap_or_else(|| {
        let home = agent_core::paths::home_or_empty_string();
        format!("{home}/.local/state/claude-lazer/key")
    });
    if on_path("claude-lazer") && std::fs::File::open(lazer_key).is_ok() {
        kit.push("claude-lazer");
    }
    if crate::sandbox::srt_refusal().is_none() {
        kit.push("srt");
    }
    if workflow_scope_held() {
        kit.push("ghwf");
    }
    fleet_base::call::emit(kit.join(" "));
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::calls::Script;
    use fleet_base::test_util::{write, Scratch};

    #[test]
    fn the_workflow_scope_is_the_first_scopes_header_listing_it() {
        let head = |s: &str| format!("HTTP/2.0 200 OK\r\nX-Oauth-Scopes: {s}\r\n\r\n{{}}");
        assert!(scopes_hold_workflow(&head("repo, workflow, read:org")));
        // NEGATIVE CONTROL: a scope that only contains the word, and a token with no list, hold none
        assert!(!scopes_hold_workflow(&head("repo, workflows")));
        assert!(!scopes_hold_workflow("HTTP/2.0 200 OK\r\n\r\n{}"));
    }

    /// workflow_scope_held over the answer WAS kept AGE seconds ago, with gh exiting RC on OUT: the answer, the
    /// gh calls made, and the word and age kept after. An answer holds 100000 s, a failed call is retried in 1000.
    fn held(age: i64, was: &str, rc: i32, out: &str) -> (bool, usize, String, i64) {
        let d = Scratch::new("worker-scope");
        let file = d.join("scope");
        write(&file, &format!("{} {was}\n", clock::now() - age));
        let s = Script::new();
        s.env("WORKFLOW_SCOPE_FILE", file.to_str().unwrap())
            .env("DISPATCH_WORKFLOW_SCOPE_TTL_S", "100000")
            .env("DISPATCH_WORKFLOW_SCOPE_RETRY_S", "1000")
            .on("gh api -i user", rc, out, "");
        let held = workflow_scope_held();
        let kept = std::fs::read_to_string(&file).unwrap();
        let (at, word) = kept.trim_end().split_once(' ').unwrap();
        let age = clock::now() - at.parse::<i64>().unwrap();
        (held, s.count("gh api"), word.into(), age)
    }

    const SCOPED: &str = "HTTP/2.0 200 OK\r\nX-Oauth-Scopes: repo, workflow\r\n\r\n{}";

    #[test]
    fn a_kept_scope_answer_is_served_until_it_is_too_old_and_gh_is_asked_then() {
        let (now, asked, ..) = held(50_000, "yes", 0, "");
        assert_eq!((now, asked), (true, 0));
        let (now, asked, ..) = held(50_000, "no", 0, SCOPED);
        assert_eq!((now, asked), (false, 0));
        // At its bound it is asked again, and the fresh answer is kept as of now.
        let (now, asked, word, age) = held(100_000, "no", 0, SCOPED);
        assert_eq!((now, asked, word.as_str()), (true, 1, "yes"));
        assert!(age < 50_000, "{age}");
        // NEGATIVE CONTROL: a token that lists no scope holds none
        let (now, asked, word, _) = held(200_000, "yes", 0, "HTTP/2.0 200 OK\r\n\r\n{}");
        assert_eq!((now, asked, word.as_str()), (false, 1, "no"));
    }

    #[test]
    fn a_failed_gh_call_keeps_the_last_answer_and_asks_again_after_the_retry() {
        for was in ["yes", "no"] {
            let (now, asked, word, age) = held(200_000, was, 1, "");
            assert_eq!((now, asked, word.as_str()), (was == "yes", 1, was));
            // Too old in 1000 s, so not asked at once and not held for the whole term.
            assert!((99_000..100_000).contains(&age), "{age}");
        }
    }
}
