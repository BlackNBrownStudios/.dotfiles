//! The verbs a fleet worker answers for the dispatching machine, native (P221): `kit`, run by
//! fleet-dispatch's front before the bash entry loads, and `workflow-scope-held`, the store op the
//! pass's host placement asks. They read no conf: a worker carries no private overlay, so every
//! setting is an environment variable with the mechanism default it had in the entry.
//!
//! `harness-ready`, `harness-prep` and `lane-sandbox` stay bash: each needs agent-run's sandbox.sh
//! (the srt start check, sandbox_load, the claude, srt and agy settings), and the port ratchet
//! allows no new bridge to it. They move with sandbox.sh's own port.
//!
//! Its `fleet-dispatch store` op (cli.rs routes it to this table):
//! workflow-scope-held                    exit 0 when this machine's gh token holds the `workflow` scope (pace.sh workflow_scope_why)

use super::op::{verdict, Ops};
use crate::ask::sys::{self, Opt};
use crate::call::say;
use crate::clock;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

const TOOL: &str = "fleet-dispatch";
const EX_CONFIG: i32 = 78; // mechanism: sysexits EX_CONFIG, the code a verb refuses with when it cannot find its checkout

pub const OPS: &Ops = &[("workflow-scope-held", &[], 0, |_| {
    Ok(verdict(workflow_scope_held()))
})];

/// The environment setting `k`, or what `fallback` builds when it is unset or empty.
fn setting(k: &str, fallback: impl FnOnce() -> String) -> String {
    match std::env::var(k) {
        Ok(v) if !v.is_empty() => v,
        _ => fallback(),
    }
}

fn state_dir() -> String {
    setting("FLEET_DISPATCH_STATE", || {
        let home = std::env::var("HOME").unwrap_or_default();
        format!("{home}/.local/state/agentctl/dispatch")
    })
}

/// `command -v`: an executable file, by its path when it has a slash, else on PATH.
fn on_path(cmd: &str) -> bool {
    let exec = |p: &Path| {
        p.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    if cmd.contains('/') {
        return exec(Path::new(cmd));
    }
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| exec(&d.join(cmd))))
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
    let num = |k: &str, d: i64| setting(k, String::new).parse().unwrap_or(d);
    let ttl = num("DISPATCH_WORKFLOW_SCOPE_TTL_S", 21600); // mechanism: how long a host's read of its gh token's workflow scope holds: one gh call each, on the human's REST budget
    let retry = num("DISPATCH_WORKFLOW_SCOPE_RETRY_S", 600); // mechanism: how soon after a failed gh call it asks again
    let gh_s = num("DISPATCH_WORKFLOW_SCOPE_GH_S", 20); // mechanism: how long it waits on its gh call before it counts as failed (a kit probe and a pass wait on it)
    let file = setting("WORKFLOW_SCOPE_FILE", || {
        format!("{}/gh-workflow-scope", state_dir())
    });
    let kept = std::fs::read_to_string(&file).unwrap_or_default();
    let mut f = kept.split_whitespace();
    let (mut at, mut held) = (
        f.next().and_then(|a| a.parse::<i64>().ok()),
        f.next().unwrap_or("").to_string(),
    );
    let now = clock::now();
    if let Some(t) = at {
        if now - t < ttl {
            return held == "yes";
        }
    }
    let r = sys::run(
        &["timeout", &gh_s.to_string(), "gh", "api", "-i", "user"],
        &Opt::quiet(),
    );
    if r.ok() {
        held = if scopes_hold_workflow(&r.out) {
            "yes"
        } else {
            "no"
        }
        .to_string();
        at = Some(now);
    } else {
        at = Some(now - ttl + retry); // a failed call is tried again in RETRY_S, not every call
    }
    if let Some(dir) = Path::new(&file).parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(
        &file,
        format!(
            "{} {}\n",
            at.unwrap_or(now),
            if held.is_empty() { "no" } else { &held }
        ),
    );
    held == "yes"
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
/// opencode, agy), srt when srt can hold a run here (`srt_refusal`), and ghwf when its gh
/// token holds the workflow scope. probe_hosts and start --host ask it on each worker, so a worker
/// takes an item on the harness it has, and a sandboxed start only where srt is.
pub fn kit(_: &[String]) -> i32 {
    let local = match crate::front::local() {
        Ok(l) => l,
        Err(e) => {
            say(TOOL, &e);
            return EX_CONFIG;
        }
    };
    let mut kit: Vec<&str> = Vec::new();
    let node = local.join("bin/fleet-node");
    if on_path("claude")
        && sys::run(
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
    if srt_refusal().is_none() {
        kit.push("srt");
    }
    if workflow_scope_held() {
        kit.push("ghwf");
    }
    crate::call::emit(kit.join(" "));
    0
}

/// Why srt cannot hold a run here, or None: a SANDBOX_SRT_NEEDS tool is missing. The same list and
/// message as sandbox.sh's sandbox_srt_refusal (the default needs there are `srt bwrap socat` on
/// Linux, `srt` elsewhere; a unit test pins the two to each other) until sandbox.sh's port makes
/// this the one copy.
fn srt_refusal() -> Option<String> {
    let needs = setting("SANDBOX_SRT_NEEDS", || {
        if cfg!(target_os = "linux") {
            "srt bwrap socat".to_string()
        } else {
            "srt".to_string()
        }
    });
    needs
        .split_whitespace()
        .find(|t| !on_path(t))
        .map(|t| format!("{t} is not on PATH"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_workflow_scope_is_the_first_scopes_header_listing_it() {
        let head = |s: &str| format!("HTTP/2.0 200 OK\r\nX-Oauth-Scopes: {s}\r\n\r\n{{}}");
        assert!(scopes_hold_workflow(&head("repo, workflow, read:org")));
        // NEGATIVE CONTROL: a scope that only contains the word, and a token with no list, hold none
        assert!(!scopes_hold_workflow(&head("repo, workflows")));
        assert!(!scopes_hold_workflow("HTTP/2.0 200 OK\r\n\r\n{}"));
    }

    #[test]
    fn srt_needs_follow_sandbox_sh() {
        let sh = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../agent-run/lib/sandbox.sh"
        ))
        .unwrap();
        assert!(sh.contains(r#"SANDBOX_SRT_NEEDS="${SANDBOX_SRT_NEEDS:-srt bwrap socat}""#));
        assert!(sh.contains(r#"SANDBOX_SRT_NEEDS="${SANDBOX_SRT_NEEDS:-srt}""#));
        assert!(sh.contains(r#"echo "$t is not on PATH""#));
    }
}
