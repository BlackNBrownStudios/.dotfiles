//! What the native verbs reach outside the store: the paths the bash entry sets (each the
//! environment's `DISPATCH_*` value, else the entry's default), and the programs it runs.
//! A path keeps its bash home until the entry goes (P239): the entry and
//! these defaults name the same files. adopt-prs and validate reach the dispatch journal
//! (logline) and the forge reads of the shared forge-pr.sh through the `forge-pr` program over
//! dispatch's project map, each the way their bash reached it. Every queue call runs in this process
//! (`queue`), as every landing does (land/landing.rs).

use crate::ask::sys::{run, Opt, Ran};
use crate::json::{self, Value};
use crate::kept::Call;
use crate::planlinks::{Commands, Feeds};
use crate::queue::moveverbs::Ends;
use std::path::PathBuf;

pub const TOOL: &str = "fleet-dispatch";
pub(crate) const EX_CONFIG: i32 = 78; // mechanism: sysexits, a conf that is missing or lost a key

fn under_home(rel: &str) -> String {
    agent_core::session::home().join(rel).display().to_string()
}

pub(super) fn or_home(name: &str, rel: &str) -> String {
    crate::env_set(name).unwrap_or_else(|| under_home(rel))
}

/// `${FLEET_DISPATCH_STATE:-$HOME/.local/state/agentctl/dispatch}`: this machine's dispatch state.
pub(super) fn state() -> String {
    or_home("FLEET_DISPATCH_STATE", ".local/state/agentctl/dispatch")
}

// The settings the start path's ops read: each the environment's value, else its default here, so a
// native verb that skips the bash entry gates a start as a pass does (P292).

/// DISPATCH_CLUSTER_PROJECTS: the projects whose work runs on the home cluster, space-separated. Only
/// their items wait while the cluster is red or unreadable (`fleet-shepherd infra`, cluster_item): on
/// 2026-11-23 a failing cluster-janitor watch turned the k3s domain red twice for 15 minutes and the
/// machine-wide gate held every start, Unity included.
pub fn cluster_projects() -> String {
    crate::var_or("DISPATCH_CLUSTER_PROJECTS", "home-config")
}

/// DISPATCH_CLUSTER_WORDS, an ERE read case-blind: an item whose title or task names one needs the
/// cluster login (rbw lives only where the login is), with no needs:cluster tag (lease.rs).
pub fn cluster_words() -> String {
    crate::var_or(
        "DISPATCH_CLUSTER_WORDS",
        "kubectl|home-k3s|port-forward|trader-db|rbw (get|add|list|unlock)",
    )
}

/// DISPATCH_FLEET_SSH_WORDS, an ERE read case-blind: an item whose title or task names one needs a
/// host that trusts only fleet_clients, a run on the Android emulator too (lease.rs).
pub fn fleet_ssh_words() -> String {
    crate::var_or(
        "DISPATCH_FLEET_SSH_WORDS",
        r"mac[- ]?mini|agent-machine|\b(on|an|use)( an| the)?( android)? emulator|emulator (run|screenshots?|bench)\b|device or emulator",
    )
}

/// DISPATCH_FORGE_BOT: the Forgejo user whose token fleet workers push and merge with. A repo that
/// grants it less than write starts only on the tools lease holder (grants.rs, lease.rs).
pub fn forge_bot() -> String {
    crate::var_or("DISPATCH_FORGE_BOT", "fleet-worker")
}

/// DISPATCH_GRANT_CACHE: the forge bot's grant on each checkout as the last probe read them, this
/// machine's (grants.rs).
pub fn grant_cache() -> String {
    or_home("DISPATCH_GRANT_CACHE", ".cache/fleet-dispatch/bot-grants")
}

/// DISPATCH_TRAINEE_REPOS: the checkouts a trainee may work in, space-separated. Its provider is a
/// free one that sees the row and the repo, so the public dotfiles checkout only (`store trainee-why`).
pub fn trainee_repos() -> String {
    crate::var_or("DISPATCH_TRAINEE_REPOS", &super::record::checkout("pub"))
}

/// LANE_CACHE: `<day> TAB <slug> TAB <verdict json>`, the verdict of an item no source could take, kept
/// for the rest of the day while lanes.yaml and harnesses.json stay as they were (held.rs). The bash
/// entry names the same file for queue.sh's writer until the entry goes.
pub fn lane_cache() -> String {
    crate::var_or(
        "LANE_CACHE",
        &dir().join("lane-cache").display().to_string(),
    )
}

/// LANE_FALLBACK_TTL seconds: a fallback verdict (model-lane could not reach its LLM) is an error, not
/// a pick, so the lane cache keeps it this long, so an outage costs one classify per item per TTL.
/// A row with no cached_at (written before the TTL) is past it.
pub fn lane_fallback_ttl() -> f64 {
    // mechanism: a retry backoff on an unreachable classifier, not an operator choice
    const TTL: f64 = 900.0;
    crate::env_set("LANE_FALLBACK_TTL").map_or(TTL, |t| super::pace::num(&t))
}

/// ITEM_SKIPS: `<slug> TAB <gate id> TAB <epoch>`, the gate each held queue item last had a skipped
/// event for (core.sh item_skip, which the bash entry points at the same file).
pub fn item_skips() -> String {
    crate::var_or("ITEM_SKIPS", &format!("{}/item-skips.tsv", state()))
}

/// The critical CPU temperature mark in C, as .local/lib/cpu-temp.sh sets FLEET_CRIT_TCTL for the
/// bash: a worker at or over it is skipped at any load (place.rs).
const CRIT_TCTL: &str = "100";

/// FLEET_CRIT_TCTL, else cpu-temp.sh's default.
pub fn crit_tctl() -> String {
    crate::var_or("FLEET_CRIT_TCTL", CRIT_TCTL)
}

/// The files a run's end is read from, as `item_end` reads them.
pub struct EndPaths {
    pub harnesses: String,
    pub run_types: String,
    /// A glob (`$HOME/.claude*/projects`): every account's transcripts.
    pub claude_projects: String,
    pub codex_sessions: String,
    pub codex_jq: String,
    pub oc_db: String,
    pub oc_jq: String,
    pub agy_runs: String,
    pub agy_jq: String,
}

impl EndPaths {
    pub fn from_env() -> EndPaths {
        EndPaths {
            harnesses: harnesses(),
            run_types: run_types(),
            claude_projects: or_home("DISPATCH_CLAUDE_PROJECTS", ".claude*/projects"),
            codex_sessions: or_home("DISPATCH_CODEX_SESSIONS", ".codex/sessions"),
            codex_jq: or_home("DISPATCH_CODEX_ROLLOUT_JQ", ".local/lib/codex-rollout.jq"),
            oc_db: or_home("DISPATCH_OPENCODE_DB", ".local/share/opencode/opencode.db"),
            oc_jq: or_home(
                "DISPATCH_OPENCODE_SESSION_JQ",
                ".local/lib/opencode-session.jq",
            ),
            agy_runs: agy_runs(),
            agy_jq: or_home("DISPATCH_AGY_RESULT_JQ", ".local/lib/agy-result.jq"),
        }
    }
}

/// HARNESSES: the gateway harness map.
pub fn harnesses() -> String {
    or_home("DISPATCH_HARNESSES", ".config/agentctl/harnesses.json")
}

/// DISPATCH_AGY_RUNS: each agy run's log (agent-agy), srt settings and tmp.
pub fn agy_runs() -> String {
    crate::env_set("DISPATCH_AGY_RUNS").unwrap_or_else(|| {
        agent_core::store::path("agy")
            .join("runs")
            .display()
            .to_string()
    })
}

/// DISPATCH_RUN_TYPES: the run-type profiles, the checkout's own file by default (run-types.sh).
pub fn run_types() -> String {
    crate::env_set("DISPATCH_RUN_TYPES").unwrap_or_else(|| {
        crate::front::local()
            .map(|l| l.join("../.config/fleet-dispatch/run-types.json"))
            .unwrap_or_default()
            .display()
            .to_string()
    })
}

/// lib/end-reasons.conf, the one copy of the end lists, beside this checkout's bash.
pub(crate) fn end_lists() -> Result<Ends, String> {
    let p = crate::front::local()?.join("lib/end-reasons.conf");
    std::fs::read_to_string(&p)
        .map(|t| Ends::parse(&t))
        .map_err(|e| format!("cannot read {}: {e}", p.display()))
}

pub use agent_core::store::dispatch_dir as dir;

/// TRAINEE_DIR: each trainee run's patch and base.
pub fn trainee_dir() -> String {
    format!("{}/trainee", state())
}

/// PROVIDER_ENDS: the provider-ends ledger provider_hold_scan writes.
pub fn provider_ends() -> String {
    format!("{}/provider-ends.tsv", state())
}

/// LANE_RUNS and LANE_EVENTS: model-lane's run log and its demote events.
pub fn lane_log(name: &str, file: &str) -> String {
    crate::env_set(name).unwrap_or_else(|| {
        agent_core::store::path("model-lane")
            .join(file)
            .display()
            .to_string()
    })
}

/// `$(words 2>/dev/null)`: the child's stdout, its trailing newlines cut, and its exit.
pub fn read(words: &[&str], stdin: Option<&str>) -> Ran {
    let mut r = run(
        words,
        &Opt {
            stdin,
            ..Opt::quiet()
        },
    );
    r.out.truncate(r.out.trim_end_matches('\n').len());
    r
}

/// `words >/dev/null`: the child's exit, its stderr shown.
pub fn quiet(words: &[&str]) -> i32 {
    run(
        words,
        &Opt {
            mute: true,
            ..Opt::default()
        },
    )
    .code
}

/// `words`: the child's exit, what it prints shown.
pub fn shown(words: &[&str]) -> i32 {
    let r = run(words, &Opt::default());
    if !r.out.is_empty() {
        use std::io::Write;
        let _ = std::io::stdout().write_all(r.out.as_bytes());
    }
    r.code
}

/// logline: one journal line under fleet-dispatch's tag; a logger that fails drops it, as the
/// bash's `|| :` did.
pub fn logline(msg: &str) {
    run(&["logger", "-t", TOOL, "--", msg], &Opt::silent());
}

/// `claude-acct <args>`, run in this process: its exit and both streams.
pub fn acct(args: &[&str]) -> Ran {
    call_ran(crate::acct::TOOL.call(args))
}

/// `agent-queue <args>`, run in this process and not started yet.
pub fn queue(args: &[&str]) -> Call {
    crate::queue::TOOL.call(args)
}

/// What a call left, both streams kept, as a child's.
pub fn call_ran(call: Call) -> Ran {
    let r = call.run();
    Ran {
        code: r.rc,
        out: r.out,
        err: r.err,
    }
}

/// `$(agent-queue <args> 2>/dev/null)`: its stdout, the trailing newlines cut, and its exit.
pub fn queue_read(args: &[&str]) -> Ran {
    let mut r = call_ran(queue(args));
    r.out.truncate(r.out.trim_end_matches('\n').len());
    r
}

/// The items of one `agent-queue list --json`, None when the list was not read whole.
pub fn queue_items(args: &[&str]) -> Option<Vec<Value>> {
    let r = queue_read(args);
    json::slurp(&r.out, "agent-queue list")
        .ok()
        .filter(|_| r.ok())
}

/// `notes board --json`, or its rows `ids` whatever version or state they are in; None when it was not read.
pub fn board(ids: &[String]) -> Option<Value> {
    json::parse(&Commands.board(ids)?)
}

/// `agent-queue <args> >/dev/null`: its exit, its stderr shown.
pub fn queue_quiet(call: Call) -> i32 {
    call.run_shown().rc
}

/// `agent-queue <args>`: its exit, what it prints shown.
pub fn queue_shown(args: &[&str]) -> i32 {
    let r = queue(args).run_shown();
    print!("{}", r.out);
    r.rc
}

/// `agent-queue move <slug> done --status cancelled --why <why>`, its stdout dropped: the exit.
pub fn cancel_item(slug: &str, why: &str) -> i32 {
    queue_quiet(queue(&[
        "move",
        slug,
        "done",
        "--status",
        "cancelled",
        "--why",
        why,
    ]))
}

/// `agent-queue show <slug> --json`: the item, None when the queue has none or answers no JSON.
pub fn show(slug: &str) -> Option<Value> {
    let r = queue_read(&["show", slug, "--json"]);
    if !r.ok() {
        return None;
    }
    json::parse(&r.out)
}

/// `agent-queue show <slug> --json --points`: the item with the size and points of the board row it
/// works (a trainee row's may live on its board row alone), None as `show` is.
pub fn show_points(slug: &str) -> Option<Value> {
    let r = queue_read(&["show", slug, "--json", "--points"]);
    json::parse(&r.out).filter(|_| r.ok())
}

/// item_state: the item's state, empty when the queue has no such item.
pub fn item_state(slug: &str) -> String {
    show(slug)
        .map(|it| crate::dispatch::key_text(&it, "state"))
        .unwrap_or_default()
}

/// The last line a failed child printed, as `${out##*$'\n'}` reads its `2>&1`: stderr's when it
/// said anything there, else stdout's.
pub fn last_line(r: &Ran) -> String {
    let text = if r.err.trim().is_empty() {
        &r.out
    } else {
        &r.err
    };
    let text = text.trim_end_matches('\n');
    text.rsplit('\n').next().unwrap_or("").to_string()
}

/// The project map dispatch reads (the entry's DISPATCH_PROJECT_MAP): `$DISPATCH_PROJECT_MAP`,
/// else project_map_file's `$PROJECT_MAP_FILE`, else the stowed one.
pub fn map_path() -> PathBuf {
    let set = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    set("DISPATCH_PROJECT_MAP")
        .or_else(|| set("PROJECT_MAP_FILE"))
        .unwrap_or_else(|| {
            agent_core::session::home().join(".config/shared-hooks/project-map.json")
        })
}

/// The project map (project-map.json), null when unreadable.
pub(crate) fn project_map() -> crate::json::Value {
    let text = std::fs::read_to_string(map_path()).unwrap_or_default();
    crate::json::parse(&text).unwrap_or(crate::json::Value::Null)
}

/// `forge-pr <words>`: one function of the shared forge-pr.sh, read over dispatch's map, as the
/// entry's `PROJECT_MAP_FILE=$DISPATCH_PROJECT_MAP` made every registry lookup read it.
/// `loud` keeps its stderr, which only the files read passed through in the bash.
pub fn forge_pr(words: &[&str], loud: bool) -> Ran {
    let map = map_path();
    let map = map.to_string_lossy();
    let mut w = vec!["forge-pr"];
    w.extend_from_slice(words);
    let env = [("PROJECT_MAP_FILE", map.as_ref())];
    run(
        &w,
        &Opt {
            quiet: !loud,
            env: &env,
            ..Opt::default()
        },
    )
}

/// so_pr_dir: the checkout a PR's repo has here, nothing for none.
pub fn pr_dir(pr: &str, project: &str) -> String {
    let r = forge_pr(&["dir", pr, project], false);
    r.out.trim_end_matches('\n').to_string()
}

/// so_ref_forgejo's answer: HOST/OWNER/REPO when it exits 0, else None (GitHub, or a forge it
/// could not read), and what it printed either way.
pub fn ref_forge(pr: &str, dir: &str) -> (Option<String>, String) {
    let r = forge_pr(&["ref-forge", pr, dir], false);
    let out = r.out.trim_end_matches('\n').to_string();
    (r.ok().then(|| out.clone()), out)
}

/// A PR ref's repo and number, `${pr%#*}` and `${pr##*#}`: each all of it with no `#`.
pub fn split_ref(pr: &str) -> (&str, &str) {
    pr.rsplit_once('#').unwrap_or((pr, pr))
}

/// Whether `s` has the shape `*/*#*`: a `/`, then a `#` after it.
pub fn is_repo_ref(s: &str) -> bool {
    s.split_once('/')
        .is_some_and(|(_, rest)| rest.contains('#'))
}

/// The bash's `[[ $w =~ ^[a-z0-9-]+$ ]]` (a harness) and `^[A-Za-z0-9_-]+$` (a session id).
pub fn harness_word(w: &str) -> bool {
    !w.is_empty()
        && w.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The defaults the bash still keeps for its own readers name what these do, so a native
    /// verb and a pass gate one start the same way until the entry goes.
    #[test]
    fn the_bash_twins_of_the_start_settings_match() {
        let read = |rel: &str| {
            std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(rel))
                .unwrap()
        };
        let temp = read("../../lib/cpu-temp.sh");
        assert!(temp.contains(&format!(": \"${{FLEET_CRIT_TCTL:={CRIT_TCTL}}}\"")));
        let entry = read("../fleet-dispatch/fleet-dispatch");
        assert!(entry.contains("\nLANE_CACHE=\"$DIR/lane-cache\""));
        assert!(entry.contains(
            "\nITEM_SKIPS=\"${FLEET_DISPATCH_STATE:-$HOME/.local/state/agentctl/dispatch}/item-skips.tsv\""
        ));
        // NEGATIVE CONTROL: a mark the lib does not set is not found
        assert!(!temp.contains(": \"${FLEET_CRIT_TCTL:=99}\""));
    }

    #[test]
    fn words_are_the_harness_and_session_id_shapes() {
        assert!(harness_word("opencode-go") && crate::queue::asks::is_id("ses_A-1"));
        // NEGATIVE CONTROL
        assert!(
            !harness_word("Codex")
                && !harness_word("")
                && !crate::queue::asks::is_id("a b")
                && !crate::queue::asks::is_id("../x")
        );
    }

    #[test]
    fn the_cuts_read_as_their_parameter_expansions() {
        assert_eq!(split_ref("o/r#12"), ("o/r", "12"));
        assert_eq!(split_ref("12"), ("12", "12"));
        assert!(is_repo_ref("o/r#1"));
        assert!(!is_repo_ref("o#1/r"));
        assert!(!is_repo_ref("12"));
    }

    #[test]
    fn a_failed_childs_last_line_is_its_stderrs_when_it_said_one() {
        let r = |out: &str, err: &str| Ran {
            code: 1,
            out: out.into(),
            err: err.into(),
        };
        assert_eq!(last_line(&r("a\nb\n", "")), "b");
        assert_eq!(last_line(&r("a\n", "x\nboard refused\n")), "board refused");
        assert_eq!(last_line(&r("", "")), "");
    }
}
