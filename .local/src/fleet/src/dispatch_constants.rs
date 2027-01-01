//! Fixed dispatch policy and the start's settings, shared by native readers and the remaining shell
//! readers: the bash entry loads every line of `constants` (core.sh dispatch_constants_load), so none
//! of these has a second default in bash.
//! constants [--name NAME]    all constants and settings as NAME TAB VALUE, or one value; unknown names refuse

// mechanism: the program name fleet-dispatch says its lines as and is started by (ask reopen, land validate).
pub const TOOL: &str = "fleet-dispatch";
// mechanism: fixed grace before escalating stuck items or expiring budget parks.
pub const DISPATCH_ORPHAN_HOURS: i64 = 72;

// What one read of an item's PR asks for (`pr_ci line` prints its PR_STATE line of it).
/// settle_item's note after `session <name>` for a run that ended with no PR and did not close its item (reapepics.rs verify_slug matches it).
pub const REAP_DIED_NOTE: &str = " ended before it closed the item";
pub const PR_STATE_JSON: &str = "state,mergeCommit,headRefOid,statusCheckRollup,mergeable";
// mechanism: fixed grace before unstarting a row with no owning item.
pub const DISPATCH_ORPHAN_ROW_HOURS: i64 = 24;
// mechanism: fixed lifetime of a cached judge skip.
pub const DISPATCH_SKIP_TTL_HOURS: i64 = 12;
// mechanism: fixed history window for repeated failure causes.
pub const DISPATCH_ROLLUP_DAYS: i64 = 7;
// mechanism: fixed recurrence count before filing a cause.
pub const DISPATCH_ROLLUP_MIN: i64 = 3;
pub const DISPATCH_ROLLUP_BOARD: &str = "agent-runtime";
pub const DISPATCH_ROLLUP_TAGS: &str = "#size/s #of/ar-4724 #low";
// mechanism: fixed recovery interval after a provider refusal.
pub const DISPATCH_PROVIDER_HOLD_MIN: i64 = 60;
// mechanism: fixed age used by the dispatch starvation readers.
pub const DISPATCH_STARVED_MIN: i64 = 60;
// mechanism: fixed repeat-move count that identifies a flapping item.
pub const DISPATCH_FLAP_MOVES: i64 = 3;
// mechanism: fixed lookback for landed items shown to the judge.
pub const DISPATCH_TWIN_DAYS: i64 = 14;
// mechanism: fixed title-word overlap for a near-item candidate.
pub const DISPATCH_TWIN_MIN: i64 = 20;
// mechanism: fixed bound on near items in a judge prompt.
pub const DISPATCH_TWIN_TOP: i64 = 5;
// mechanism: fixed title width in the near-item prompt.
pub const DISPATCH_TWIN_CHARS: i64 = 200;
// mechanism: fixed detail width in the judge prompt.
pub const DISPATCH_DETAIL_CHARS: usize = 800;
// mechanism: fixed wait for an already-held start lock.
pub const DISPATCH_START_WAIT: i64 = 120;
// mechanism: fixed start grace before checking a missing session.
pub const DISPATCH_REAP_GRACE: i64 = 600;
// mechanism: fixed separation between two missing-session witnesses.
pub const DISPATCH_REAP_CONFIRM: i64 = 120;
// mechanism: fixed unanswered-worker interval before requeue.
pub const DISPATCH_HOST_DEAD: i64 = 1800;
// mechanism: fixed age for treating a requested item as a fresh human ask.
pub const DISPATCH_ASK_FRESH_H: i64 = 24;
pub const DISPATCH_LANE_FLOOR: &str = "sonnet";
// The bound on each of a start's two store syncs (the push here, the pull on the worker), its wait on the
// sync lock included, so a slow remote holds a pass about two minutes at most (startfresh.rs worker_pull).
// measured: a full sync 8 to 16 s on the busy fleet home (2026-12-02), p99 16s
// mechanism: a bound on one sync, near four times its measured p99
pub const WORKER_PULL_SECS: i64 = 60;
// A start's `wt new --host` deadline, never the pass's SSH_DEADLINE: #5454 handed `--host` an
// unmeasured 90 s and on 2026-12-11..13 it failed 264 starts that took 81 to 90 s (ar-9172). Past it the
// worker is wedged (an OOM host that keeps its ssh link, ar-646), skipped for the rest of the run, and the
// item stays queued. measured: 452 starts' "wt" step, start steps lines in fleet-dispatch*.stderr.log on the
// workstation, razer-laptop and hp-victus, 2026-12-07..14: p50 5 s, p90 34 s, max 84 s (starts past 90 s
// were cut, so the tail is longer), p99 67s
// mechanism: a bound on one wt new, over four times its measured p99
pub const DISPATCH_START_SSH_S: i64 = 300;
// The longest a reap's (or a start's) close of a red watch item waits for the Sentinel loop's lock
// (reap_close_ok). The close waited out the loop's own 600 s: three closes behind an agent probe held one
// reap 994 s and stood the next passes' reaps down (2026-11-29, ar-6530). A busy lock leaves the item in
// review, and the next pass's close is the recheck. Not measured.
// mechanism: a lock wait whose miss only defers the close to the next pass
pub const REAP_WATCH_WAIT_S: i64 = 30;

/// The start's settings: each is the environment's value when it is set and not empty, else the
/// default here ([`setting`]), so a native start reads the same value the bash entry does.
pub const SETTINGS: &[(&str, &str)] = &[
    // Projects whose work runs on the home cluster: only their items wait while the cluster is red or
    // unreadable (`fleet-shepherd infra`; `cluster_item` in pace.rs, pick.rs, lease.rs). On 2026-11-23 a
    // failing cluster-janitor watch turned the k3s domain red twice for 15 minutes and the machine-wide
    // gate held every start, Unity included.
    ("DISPATCH_CLUSTER_PROJECTS", "home-config"),
    // ERE, case-blind: an item whose title or task names one needs the cluster login (rbw lives only
    // where the login is) with no needs:cluster tag (lease.rs). sops and ansible-playbook are here as
    // rbw is: a worker keeps no age key, so a row rotating a secret into a *.sops.yaml started on
    // hp-victus and could not decrypt (ar-8848). The word "sops" alone in prose does not match: only a
    // sops command or a *.sops.yaml file does (a prose mention of the file is held too).
    (
        "DISPATCH_CLUSTER_WORDS",
        r"kubectl|home-k3s|port-forward|trader-db|rbw (get|add|list|unlock)|sops (-[a-z]|--[a-z-]+|set|edit|decrypt|encrypt|updatekeys|rotate|exec-env|exec-file|publish)|\.sops\.ya?ml|ansible-playbook",
    ),
    // ERE, case-blind: an item whose title or task names one needs a host that trusts only
    // fleet_clients (a run on the Android emulator too, not a CI row about its job: no fleet worker has
    // the SDK, and pmp-528 filled razer-laptop's slice with its own, ar-11404), so it starts on the
    // tools lease holder with no needs:fleet-ssh tag (lease.rs).
    (
        "DISPATCH_FLEET_SSH_WORDS",
        r"mac[- ]?mini|agent-machine|\b(on|an|use)( an| the)?( android)? emulator|emulator (run|screenshots?|bench)\b|device or emulator",
    ),
    // The Forgejo user whose token fleet workers push and merge with: a repo granting it less than
    // write starts only on the tools lease holder (grants.rs, lease.rs).
    ("DISPATCH_FORGE_BOT", "fleet-worker"),
    // mechanism: how long one read of the forge bot's grant on a repo may take (one try); a forge that
    // misses it skips the rest of the probe's reads (grants.rs). Not measured.
    ("DISPATCH_GRANT_READ_S", "10"),
    // mechanism: how long a fallback lane verdict (model-lane could not reach its LLM) is kept: a retry
    // backoff, so an outage costs one classify per item per TTL, not per pass, and the item routes on
    // the real pick once the classifier answers (held.rs lane_cached).
    ("LANE_FALLBACK_TTL", "900"),
    // The bound on a local `wt new` in a start: past it the wt is killed and the item stays queued (a
    // local `wt new` had no bound and one wedged start held the kick and the pass lock for 4 h,
    // 2026-12-15, ar-9889, ar-9900). measured: 558 local starts' "wt" step, start steps lines in
    // fleet-dispatch*.stderr.log on the workstation through 2026-12-16: p50 5 s, max 316 s (a
    // validate start that succeeded), p99 41s
    ("DISPATCH_START_WT_S", "600"),
    // The critical Tctl (C) place.rs places nothing on a worker at. Its home is .local/lib/cpu-temp.sh,
    // which fleet-assess and boot-cause source; the test below holds this copy to it.
    ("FLEET_CRIT_TCTL", "100"),
    // An adopt item's close that cites a decision (ERE, case-blind: the land brief's close reasons) closes it
    // cancelled as done and drops its row (settle-closed, dispatch/reapclose.rs).
    (
        "DISPATCH_CLOSE_DECISION",
        "superseded by #[0-9]+|on its base at [0-9a-f]{7,40}",
    ),
    // ERE, case-blind: the answers of a cited ask that decide a close (settle-closed).
    ("DISPATCH_CLOSE_ANSWERS", "close|drop|cancel"),
    // mechanism: how long before closedAt a PR comment may be made to be the close's own (gh pr close -c
    // posts it a second before).
    ("DISPATCH_CLOSE_COMMENT_S", "300"),
];

/// The setting `name` in force: the environment's value, else its default.
pub fn setting(name: &str) -> String {
    crate::env_set(name).unwrap_or_else(|| {
        crate::table_default(SETTINGS, name)
            .unwrap_or_default()
            .to_string()
    })
}

const EXPORTS: &[(&str, &dyn std::fmt::Display)] = &[
    (stringify!(DISPATCH_ORPHAN_HOURS), &DISPATCH_ORPHAN_HOURS),
    (stringify!(PR_STATE_JSON), &PR_STATE_JSON),
    (stringify!(REAP_DIED_NOTE), &REAP_DIED_NOTE),
    (
        stringify!(DISPATCH_ORPHAN_ROW_HOURS),
        &DISPATCH_ORPHAN_ROW_HOURS,
    ),
    (
        stringify!(DISPATCH_SKIP_TTL_HOURS),
        &DISPATCH_SKIP_TTL_HOURS,
    ),
    (stringify!(DISPATCH_ROLLUP_DAYS), &DISPATCH_ROLLUP_DAYS),
    (stringify!(DISPATCH_ROLLUP_MIN), &DISPATCH_ROLLUP_MIN),
    (stringify!(DISPATCH_ROLLUP_BOARD), &DISPATCH_ROLLUP_BOARD),
    (stringify!(DISPATCH_ROLLUP_TAGS), &DISPATCH_ROLLUP_TAGS),
    (
        stringify!(DISPATCH_PROVIDER_HOLD_MIN),
        &DISPATCH_PROVIDER_HOLD_MIN,
    ),
    (stringify!(DISPATCH_STARVED_MIN), &DISPATCH_STARVED_MIN),
    (stringify!(DISPATCH_FLAP_MOVES), &DISPATCH_FLAP_MOVES),
    (stringify!(DISPATCH_TWIN_DAYS), &DISPATCH_TWIN_DAYS),
    (stringify!(DISPATCH_TWIN_MIN), &DISPATCH_TWIN_MIN),
    (stringify!(DISPATCH_TWIN_TOP), &DISPATCH_TWIN_TOP),
    (stringify!(DISPATCH_TWIN_CHARS), &DISPATCH_TWIN_CHARS),
    (stringify!(DISPATCH_DETAIL_CHARS), &DISPATCH_DETAIL_CHARS),
    (stringify!(DISPATCH_START_WAIT), &DISPATCH_START_WAIT),
    (stringify!(DISPATCH_REAP_GRACE), &DISPATCH_REAP_GRACE),
    (stringify!(DISPATCH_REAP_CONFIRM), &DISPATCH_REAP_CONFIRM),
    (stringify!(DISPATCH_HOST_DEAD), &DISPATCH_HOST_DEAD),
    (stringify!(DISPATCH_ASK_FRESH_H), &DISPATCH_ASK_FRESH_H),
    (stringify!(DISPATCH_LANE_FLOOR), &DISPATCH_LANE_FLOOR),
    (stringify!(WORKER_PULL_SECS), &WORKER_PULL_SECS),
    (stringify!(DISPATCH_START_SSH_S), &DISPATCH_START_SSH_S),
    (stringify!(REAP_WATCH_WAIT_S), &REAP_WATCH_WAIT_S),
];

fn values() -> Vec<(&'static str, String)> {
    EXPORTS
        .iter()
        .map(|(name, value)| (*name, value.to_string()))
        .chain(SETTINGS.iter().map(|(name, _)| (*name, setting(name))))
        .collect()
}

pub fn output(name: Option<&str>) -> Result<String, String> {
    let values = values();
    match name {
        Some(name) => values
            .into_iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value)
            .ok_or_else(|| format!("constants: unknown name {name}")),
        None => Ok(values
            .into_iter()
            .map(|(key, value)| format!("{key}\t{value}"))
            .collect::<Vec<_>>()
            .join("\n")),
    }
}

/// logline: one journal line under fleet-dispatch's tag; a logger that fails drops it, as the
/// bash's `|| :` did.
pub fn logline(msg: &str) {
    crate::child::run(
        &["logger", "-t", TOOL, "--", msg],
        &crate::child::Opt::silent(),
    );
}

/// The project map dispatch reads (the entry's DISPATCH_PROJECT_MAP): `$DISPATCH_PROJECT_MAP`,
/// else `$PROJECT_MAP_FILE` (`agent-core project map-file`), else the stowed one.
pub fn map_path() -> std::path::PathBuf {
    let set = |k: &str| crate::env_set(k).map(std::path::PathBuf::from);
    set("DISPATCH_PROJECT_MAP")
        .or_else(|| set("PROJECT_MAP_FILE"))
        .unwrap_or_else(|| {
            agent_core::session::home().join(".config/shared-hooks/project-map.json")
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_export_preserves_string_values_and_refuses_unknown_names() {
        let all = output(None).unwrap();
        assert!(all.lines().all(|line| line.split_once('\t').is_some()));
        assert!(all.contains(&format!("DISPATCH_ROLLUP_TAGS\t{DISPATCH_ROLLUP_TAGS}")));
        assert_eq!(
            output(Some("DISPATCH_ROLLUP_TAGS")).unwrap(),
            DISPATCH_ROLLUP_TAGS
        );
        assert!(output(Some("DISPATCH_UNKNOWN")).is_err());
    }

    #[test]
    fn a_setting_is_the_environment_else_its_default() {
        let s = fleet_base::test_util::calls::Script::new();
        s.env("DISPATCH_FORGE_BOT", "bot-x")
            .env("DISPATCH_START_WT_S", "");
        assert_eq!(setting("DISPATCH_FORGE_BOT"), "bot-x");
        assert_eq!(setting("DISPATCH_START_WT_S"), "600");
        assert_eq!(output(Some("DISPATCH_FORGE_BOT")).unwrap(), "bot-x");
        drop(s);
        assert_eq!(
            crate::table_default(SETTINGS, "DISPATCH_CLUSTER_PROJECTS"),
            Some("home-config")
        );
        assert_eq!(
            crate::table_default(SETTINGS, "DISPATCH_NOT_A_SETTING"),
            None
        );
        assert!(SETTINGS
            .iter()
            .filter(|(k, _)| k.ends_with("_S") || k.ends_with("_TTL"))
            .all(|(_, v)| v.parse::<u64>().is_ok()));
    }

    /// A constant of EXPORTS is no setting: no loader puts it in the environment since the bash entry went
    /// (P239c), so `setting` read it as "" and the pass asked model-lane `--floor ''` (P239d). Every
    /// `setting` call in the crate, qualified or through a `use` of it, names a SETTINGS key.
    #[test]
    fn every_setting_call_names_a_setting() {
        fn walk(dir: &std::path::Path, out: &mut Vec<(String, String)>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    let text = std::fs::read_to_string(&p).unwrap();
                    let call = if text.contains("use crate::dispatch_constants::setting;") {
                        "setting(\""
                    } else {
                        "dispatch_constants::setting(\""
                    };
                    for part in text.split(call).skip(1) {
                        let name = part.split('"').next().unwrap_or("").to_string();
                        out.push((p.display().to_string(), name));
                    }
                }
            }
        }
        let mut calls = Vec::new();
        walk(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut calls,
        );
        assert!(!calls.is_empty());
        let unknown: Vec<_> = calls
            .iter()
            .filter(|(_, n)| crate::table_default(SETTINGS, n).is_none())
            .collect();
        assert!(
            unknown.is_empty(),
            "setting() of a name SETTINGS lacks: {unknown:?}"
        );
    }

    #[test]
    fn the_crit_tctl_default_is_cpu_temps() {
        let lib = include_str!("../../../lib/cpu-temp.sh");
        let line = format!(
            ": \"${{FLEET_CRIT_TCTL:={}}}\"",
            crate::table_default(SETTINGS, "FLEET_CRIT_TCTL").unwrap()
        );
        assert!(
            lib.lines().any(|l| l.trim() == line),
            "cpu-temp.sh lacks {line}"
        );
    }

    #[test]
    fn a_shell_value_survives_the_tab_line() {
        // The bash loader splits each line at its first tab: no value may hold a tab or a newline.
        assert!(values()
            .iter()
            .all(|(_, v)| !v.contains('\t') && !v.contains('\n')));
    }
}
