//! The settings the native verbs read, as the bash entry's `: "${KEY:=default}"` lines set them: the
//! environment's value when it is set and not empty, else the default here. The defaults are the entry's
//! own text; `the_defaults_are_the_bash_entrys` pins each, so a changed default fails in one place.
//! A default that is one bare name of bench/own_reads.rs is a read made in this process, no program.

use std::path::{Path, PathBuf};

/// `KEY`, its default as the entry writes it (`$HOME`, `$PUB`, `$PRIV` and `$BOARD_SHIP_DAYS` expand in [`get`]).
pub const DEFAULTS: &[(&str, &str)] = &[
    ("BENCH_QUEUE_DAYS", "7"),
    ("KPI_THRESHOLDS", "$HOME/.config/agentctl/kpi-thresholds"),
    (
        "BENCH_HARNESSES",
        "$HOME/.config/agentctl/harnesses.json",
    ),
    ("BENCH_SOURCES_CMD", "acct_status"),
    ("BENCH_HOLDS_CMD", "dispatch_holds"),
    (
        "BENCH_ITEMS_CMD",
        concat!("queue_view ", fleet_store::queue::requests::active_cut!()),
    ),
    (
        "BENCH_DONE_ITEMS_CMD",
        concat!("queue_view ", fleet_store::queue::requests::done_cut!()),
    ),
    (
        "BENCH_CHURN_MERGES_CMD",
        "git -C $PUB log origin/main --first-parent --since=60.days.ago --format=%cd --date=format-local:%Y-%m-%d",
    ),
    ("BENCH_INGEST", "$HOME/.local/state/notes/ingest.jsonl"),
    (
        "BENCH_BOARD_CMD",
        "notes board --json --done-days $BOARD_SHIP_DAYS",
    ),
    ("BENCH_ROADMAP_CMD", "notes projects --roadmap"),
    ("BENCH_DOCTOR_PROJECTS_CMD", "notes doctor --projects"),
    ("BENCH_CI_MATCH_CMD", "hub ci --pool-match"),
    (
        "BENCH_RUNS_TSV",
        "${XDG_STATE_HOME:-$HOME/.local/state}/unity-test-runs/runs.tsv",
    ),
    ("BENCH_MERGEABLE_BUDGET_S", "30"),
    ("LEDGER_CONF_DIR", "$HOME/.config/agentctl/agents"),
    ("TRIAGE_SYSTEMCTL", "systemctl"),
    (
        "TRIAGE_ERR_RE",
        "error|fatal|traceback|failed|argument list too long|command not found|no such file|: line [0-9]+: ",
    ),
    (
        "TRIAGE_INFO_RE",
        "^([^ :]+: (kick: )?started [0-9]+ queue item|inbox-triage: [^:]+: left in [^:]+: .*#from/fleet-bench |HEAD is now at |[^ :]+: line [0-9]+: warning: )",
    ),
    ("REDS_DAYS", "7"), // set-by: a hand run or a test names another window
    ("TRIAGE_ITEMS_CMD", "queue_view --state all"),
    ("TRIAGE_RED_CMD", "bench_red_items"),
    ("TRIAGE_FIX_TRIES", "2"),
    ("TRIAGE_ESCALATE_MODEL", "opus"),
    (
        "TRIAGE_HELD_FILE",
        "${XDG_STATE_HOME:-$HOME/.local/state}/agentctl/triage-held",
    ),
    ("TRIAGE_HOLD_CMD", "stage_free promote"),
    (
        "TRIAGE_RED_SINCE_FILE",
        "${XDG_STATE_HOME:-$HOME/.local/state}/agentctl/triage-red-since",
    ),
    ("LANDED_DAYS", "14"), // set-by: a hand run or a test names another window
    (
        "BENCH_FLEET_COST_FILE",
        "${XDG_STATE_HOME:-$HOME/.local/state}/fleet/fleet-cost.json",
    ),
    ("BENCH_ASKS_ALL_CMD", "ask_list"),
    ("BENCH_COMMS_CMD", "comms-lint"),
    (
        "BENCH_VITALS",
        "you=human_answered_per_day,buzzes_per_day outcome=requested_unstarted_h,landed_unverified quality=rework_candidate_7d,first_pass_share cost=cost_per_merged_item",
    ),
    ("BENCH_LESSONS_CMD", "outcome_lessons"),
    ("BENCH_PROJECTS_CMD", "notes projects --stats --json"),
    ("BENCH_ALL_ITEMS_CMD", "queue_view --state all"),
    ("BENCH_BOARD_IDS_CMD", "notes board --json"),
    ("BENCH_UPSERT_LOCK_WAIT", "120"),
    ("BENCH_STOPPED_CMD", "dispatch_stopped"),
    (
        "BENCH_SCORECARD_DIR",
        "$HOME/.notes/lab/projects/current/agent-runtime/docs/bench",
    ),
];

/// The values nothing sets: fixed, so the environment never overrides one. Shell code that uses one has it
/// as a plain `KEY=value` line in the entry, and `the_fixed_values_have_no_switch` holds the two equal.
pub const FIXED: &[(&str, &str)] = &[
    // the most often sample refreshes the fleet-cost file, a failed run included
    ("BENCH_FLEET_COST_EVERY_MIN", "30"),
    // scored ETAs a basis needs before its median ratio scales new ones
    ("BENCH_CAL_MIN_N", "5"),
    // the clamp on that factor: a few odd runs cannot shrink an ETA to nothing, nor stretch it to days
    ("BENCH_CAL_MIN", "0.25"),
    ("BENCH_CAL_MAX", "4"),
    ("BENCH_GUARD_RECUR", "2"),
    ("BENCH_GUARD_SEEN", "3"),
    ("TRIAGE_WATCH_AFTER", "1800"),
    // triage: the window a cause's fix items are counted in
    ("TRIAGE_FIX_DAYS", "7"),
    // triage: a cause whose ask was cancelled (not by triage) is not asked again this long after the cancel
    ("TRIAGE_ASK_HOLD_SEC", "86400"),
    // triage: the latest a red fix's proves_at counts after the item closed, and the days back a CronJob's fix is read
    ("TRIAGE_PROVES_MAX", "86400"),
    ("TRIAGE_PROVES_DAYS", "35"),
    // the merged PRs `sections` covers
    ("BENCH_SECTIONS_DAYS", "7"),
    // sections the scorecard prints, by gate hours
    ("BENCH_SECTIONS_TOP", "15"),
    // the subquery step of the points read, and the slack a series may start late by before its window reads short
    ("BENCH_POINTS_STEP_MIN", "15"),
    // review: how far back a held cursor reaches, so a PR that never counts drops out
    ("BENCH_REVIEW_MAX_DAYS", "7"),
    // effect: the window on each side of a change, and the relative move inside which it is flat
    ("BENCH_EFFECT_DAYS", "14"),
    ("BENCH_EFFECT_FLAT", "0.1"),
    // the oldest open rows `board` lists per board; --oldest picks another
    ("BOARD_OLDEST", "5"),
    // complete days running that filed must exceed closed for `churn --check` to trip
    ("CHURN_RUN_DAYS", "3"),
    // reds: hours after a cleanup merge that a new red counts against it
    ("HOLD_HOURS", "24"),
    // the window `inflow` counts arrivals over
    ("INFLOW_DAYS", "14"),
    // triage: the runs whose stderr is read for error signatures
    ("TRIAGE_LOG_HOURS", "24"),
    // triage: seconds a red may be gone (a flap) and keep its since-day; past it, a red is a new one
    ("TRIAGE_RED_GAP", "21600"),
    // hours a scorecard and the headline cover
    ("BENCH_WINDOW_H", "24"),
    // two sampler cadences: a longer gap is a sampler outage, not time spent
    ("BENCH_GAP_CAP_MIN", "20"),
    // the done items `sizes` calibrates on
    ("BENCH_SIZES_DAYS", "28"),
    // items with work_min a size needs before it is calibrated
    ("BENCH_SIZES_MIN", "10"),
    // closes of a red's family it came back after that make it a loop
    ("TRIAGE_CAUSE_BACKS", "2"),
    // merged fixes in the window before a fix in hand gets a due time
    ("REDS_ETA_SAMPLES", "5"),
    // triage: TRIAGE_WATCH_AFTER for a high or urgent watch
    ("TRIAGE_WATCH_HIGH_AFTER", "900"),
    // minutes a phase takes before anything is measured
    ("BENCH_DEFAULT_PHASE_MIN", "60"),
    ("BENCH_PRS_QUERY", "is:pr is:open author:@me archived:false"),
    ("BENCH_INTAKE_TAIL", "1000"),
    ("PRIO_SAMPLE", "3"),
    // a lesson the dream sweep found again this many times must name its enforced_by (lessons seen)
    ("RULES_LESSON_SEEN", "2"),
    // a transport failure on a stderr line naming github.com: GitHub did not answer a rule's measure
    ("RULES_UNANSWERED_RE", "HTTP 5[0-9][0-9]|connection (refused|reset)|i/o timeout|TLS handshake timeout|context deadline exceeded|unexpected EOF"),
    // the files a session reads as rules (instruction-homes.json kinds global, repo, skill, role,
    // shared-docs), as repo paths; SKIP names the generated copies that would list a change twice
    ("RULES_CHANGED_ERE", r#"(^|/)(CLAUDE|AGENTS)\.md$|(^|/)SKILL\.md$|^\.claude/rules/|^\.config/rulesync-global/|^\.local/src/docs/|^\.config/agentctl/(roles|prompts)/|(^|/)docs/([^/]+/)*[^/]*standards\.md$"#),
    ("RULES_CHANGED_SKIP_ERE", r#"^\.config/opencode/"#),
    // frontmatter dates, not rule text
    ("RULES_CHANGED_NOISE_ERE", "^(reviewed|last_reviewed): "),
    // seconds per gh call; the briefing waits on it
    ("RULES_CHANGED_GH_TIMEOUT", "60"),
    ("GATE_HOOKS_DIR", ".claude/hooks"),
    // a line of its own, bash or Rust
    ("GATE_MARKER_ERE", "^[[:space:]]*(#|//)[[:space:]]*gate:[[:space:]]*([a-z0-9][a-z0-9-]*)[[:space:]]*$"),
    // a hook file that holds one needs a marker
    ("GATE_DENY_ERE", r#"permissionDecision.+deny|"?decision"?[: ]+"block"|exit 2"#),
    // an added line in a tool that holds one needs a marker within GATE_NEAR lines above
    ("GATE_REFUSE_ERE", "(^|[^[:alnum:]_.-])(die|refuse|deny|denied)[ (]|(^|[^[:alnum:]_.])fail[(]|refuses |refused|permissionDecision|exit 2"),
    ("GATE_NEAR", "6"),
    // a roster host whose newest row is older reads dark, a dead runner is not a flat count
    ("WORKTREE_GC_STALE_H", "48"),
    // how long a read with no kept result waits on one already running before it runs its own
    // mechanism: twice the slowest seen, kpi 112 s
    ("BENCH_KEPT_WAIT_S", "300"),
    // the verbs answered through kept, which kept-step refreshes, plain and --json
    ("BENCH_KEPT_VERBS", "kpi ledger rules"),
];

/// The settings the reds read whose `: "${KEY:=default}"` line is a shared lib's under `.local/lib`
/// (board-keys, triage-routes, main-state): `KEY` and its default as written there.
pub const LIB_DEFAULTS: &[(&str, &str)] = &[
    ("KPI_BOARD", fleet_store::board_keys::KPI_BOARD),
    (
        "TRIAGE_REDS_FILE",
        "${XDG_STATE_HOME:-$HOME/.local/state}/agentctl/triage-reds",
    ),
    (
        "TRIAGE_SPENT_FILE",
        "${XDG_STATE_HOME:-$HOME/.local/state}/agentctl/triage-spent",
    ),
    ("MAIN_STALE_HOURS", "72"),
    ("MAIN_CACHE", "${XDG_CACHE_HOME:-$HOME/.cache}/fleet"),
];

/// The settings the entry has no line for, as nothing in bash reads them.
pub const OWN_DEFAULTS: &[(&str, &str)] = &[
    // + a project: each project's name, profile and dir, all the epics page needs of it
    ("BENCH_PROJECT_DIRS_CMD", "notes projects --dirs --json"),
    // the sample verb (sample_run.rs). Given <state file> <now>: the live session rows, or status 1
    // and why the document is stale or missing; not a --write pass of its own (ar-6797)
    ("BENCH_SESSIONS_CMD", "agent-core state rows"),
    // measured phases a session or project needs before its median makes ETAs
    ("BENCH_BASIS_MIN_N", "3"),
    // an item's names an agent-hold grant can give, and the check that exits 1 while a hold in force
    // holds them (session_holds)
    ("BENCH_GRANT_NAMES_CMD", "queue_grant_names"),
    // fleet-triage improve (src/triage): the row and item record, given --days N
    ("BENCH_LOG_CMD", "notes log --json"),
    ("BENCH_HOLD_CHECK_CMD", "agent-hold check"),
    // what the Queue tab's pipeline line reads; pushed to the peers only from this default path
    (
        "PIPELINE_SNAPSHOT",
        "${XDG_STATE_HOME:-$HOME/.local/state}/agentctl/pipeline/pipeline.json",
    ),
    // each project's card: its state and open window, joined once in hub-core
    ("BENCH_HUB_PROJECTS_CMD", "hub projects --json"),
    ("BENCH_FLEET_COST_CMD", "agent-usage fleet-cost --json"),
    // past this the live progress file seals: the most of it a store sync re-hashes and pushes
    ("BENCH_PROGRESS_SEAL_BYTES", "4194304"),
    ("BENCH_QUEUE_STATS_CMD", "queue_stats"),
    ("BENCH_MIX_CMD", "queue_mix"),
    ("BENCH_LEAD_DAYS", "28"),
    ("BENCH_RELEASES_CMD", "hub releases --json"),
    ("BENCH_RELEASED_CMD", "release-state released"),
    ("BENCH_VERDICTS_CMD", "dispatch_verdicts"),
    (
        "BENCH_SYNC_CMD",
        "timeout 30 store-sync-age --peers --notes",
    ),
    ("BENCH_DUPS_CMD", "timeout 60 skill-drift --dups --json"),
    (
        "BENCH_BASH_LEFT_CMD",
        "timeout 60 $PUB/tests/lint-port-ratchet.py --root $PUB --bash-left origin/main",
    ),
    ("BENCH_STEPS_CMD", "notes log --steps --json"),
    // the one denial record every hook appends to (.claude/hooks/hooklib.py record); `guards` reads it
    (
        "BENCH_DENIALS",
        "${XDG_STATE_HOME:-$HOME/.local/state}/guards/denials.jsonl",
    ),
    ("CHAIN_DAYS", "7"),
    ("CHAIN_LOCK_WAIT_S", "600"),
    // minutes an inbox line may wait on intake before `--check inbox-age` names it;
    // intake files a line in about 2 (p90), so one a day old has nobody on it
    ("BENCH_INBOX_LATE_MIN", "1440"),
    // hub Home's ranked NEEDS YOU (hub_core::home::needs)
    ("BENCH_NEEDS_CMD", "hub needs --json"),
    // the trees scanned for model launches, colon-separated
    ("LEDGER_SRC", "$PUB/.local:$PUB/.config:$PUB/.claude/skills:$PRIV/.local:$PRIV/.config:$PRIV/.claude/skills"),
    ("LEDGER_BASELINE", "$HOME/.config/agentctl/ledger-baseline"),
    // its "Model calls outside agentctl-run" table: the files allowed to launch a model on their own
    ("LEDGER_PIPELINES", "$HOME/.config/agentctl/PIPELINES.md"),
    // the counts --check holds to the baseline; a direct launch is held per file (launches.rs)
    ("LEDGER_GATED", "runners timers"),
    ("RULES_REGISTER", "$HOME/.config/agentctl/rules.jsonl"),
    // review=N: the most rule rows that may name no check but review; lower it when rows gain one
    ("RULES_PROSE_BASELINE", "$HOME/.config/agentctl/rules-prose-baseline"),
    // seconds one rule's measure may run
    ("RULES_MEASURE_TIMEOUT", "20"),
    // the global rule files: a row sourced here must say where it applies (`layer`)
    ("RULES_GLOBAL_SOURCES", "~/.claude/CLAUDE.md:~/.dotfiles-private/.claude/CLAUDE.md"),
    // mechanism: merged PRs one GraphQL read of their files names, kept under its node limit
    ("RULES_CHANGED_BATCH", "50"),
    // the code that holds a gate (a refusal, a deny, a block or a route to the human), under GATE_ROOT
    // (rules_gates.rs)
    ("GATE_TOOLS", ".local/src/fleet/src/propose.rs .local/src/fleet/src/hold .local/src/fleet/src/dispatch/entry.rs .local/src/fleet/src/land/gate .local/src/fleet/src/land/run .local/src/fleet/src/stop_hook"),
    // a pending ask older than this is stale
    ("ASK_STALE_DAYS", "14"),
    // the registry systems, each with the skill that names it
    ("BENCH_SYSTEMS_CMD", "timeout 60 skill-drift --systems --json"),
    // the config repos by HEAD, colon-separated
    ("BENCH_CONFIG_REPOS", "$PUB:$PRIV"),
    ("BENCH_GATES_CMD", "gate-guard"),
    // the judge lanes scored against their ground truth: `kpi --json`
    ("BENCH_JUDGE_CMD", "judge-eval"),
    // the Owners rows' counts: `count --json` is {owner_debt, unowned}, the one place they are worked out
    ("BENCH_OWNERS_CMD", "fact-owners"),
    // a kept read older than FRESH_S, up to this, is still the answer while one refresh runs behind;
    // past it the read runs now; 0 keeps nothing (tests)
    // mechanism: a day, past which a count is no answer for a daily read
    ("BENCH_KEPT_MAX_S", "86400"),
    // <verb>[_json].out a kept read; derived, so host-local and out of the agent store
    (
        "BENCH_KEPT_DIR",
        "${XDG_STATE_HOME:-$HOME/.local/state}/fleet-bench/kept",
    ),
    // the kept verbs a machine off the lease holder reads from the holder, whose kept result is the
    // answer (ledger and rules read this machine's own sources)
    ("BENCH_HOP_VERBS", "kpi"),
];

/// How old a chain count `chain --kpi` reuses: under the chain-<key> watches' 1h interval.
// limit(fact): a count older than this is taken again, ahead of the watch's next hour
pub const CHAIN_SNAPSHOT_MAX_S: i64 = 3300;
/// A board_orphan_started sighting written this long before a count restarts there (orphan-held).
// mechanism: twice the reuse age, the longest two counts that follow each other sit apart
pub const CHAIN_ORPHAN_GAP_S: i64 = 2 * CHAIN_SNAPSHOT_MAX_S;
/// The chain KPIs whose count reads the fix watermark: only these read a count per watermark
/// (chain_verbs.rs snapshot); a new reader of it in a count must be named here.
pub const CHAIN_FIX_KEYS: &str = "untracked_merged_prs merged_open_rows reds_unfixed";
/// The KPI table rows `chain` prints and grades; the entry reads the same file and says what each counts.
pub const KPI_CHAIN: &str = include_str!("../../../../../lib/chain-kpis.conf").trim_ascii();
pub use fleet_store::planlinks::BOARD_GATED_RE;
/// The nightly copy scan reads `?` once it is this old: one missed night still reads.
// limit(fact): the scan is nightly, so a second missed night means the figure is not current
pub const BENCH_STOCK_MAX_AGE_H: i64 = 48;
/// The dispatch record's lines the pipeline reads: more than a day of passes (about 1000, 2026-11-23).
// mechanism: the read bound of the dispatch record, past a day of passes
pub const BENCH_RECORD_TAIL: usize = 5000;

/// `$KEY` when set and not empty, else what `or` gives.
fn env_or(key: &str, or: impl FnOnce() -> String) -> String {
    fleet_base::env_set(key).unwrap_or_else(or)
}

/// `$<over>`, else `<agent store>/<store>/<file>`; empty when the store cannot be named.
fn in_store(over: &str, store: &str, file: &str) -> String {
    env_or(over, || {
        agent_core::store::dir(store)
            .map(|d| d.join(file).display().to_string())
            .unwrap_or_default()
    })
}

/// `${AGENTCTL_STATE_DIR:-$HOME/.local/state/agentctl}/<rel>`.
fn agentctl_state(rel: &str) -> String {
    agent_core::paths::home_state_dir("AGENTCTL_STATE_DIR", "agentctl")
        .join(rel)
        .display()
        .to_string()
}

/// The last nightly notes doctor, which agentctl-project-index writes to the synced store (ar-6518).
pub fn doctor_last() -> String {
    in_store("BENCH_DOCTOR_LAST", "bench", "doctor.last")
}

/// The last night's copy stock, which agentctl-docs-cleanup writes to the synced store.
pub fn stock_last() -> String {
    in_store("BENCH_STOCK_LAST", "bench", "stock.last")
}

/// The last dispatch pass's gate and its standing hold.
pub fn headroom() -> String {
    env_or("BENCH_HEADROOM", || {
        agent_core::store::dispatch_dir()
            .join("headroom.json")
            .display()
            .to_string()
    })
}

/// One JSON line per dispatch pass (dispatch/pass_lines.rs, pass-record).
pub fn passes() -> String {
    env_or("BENCH_PASSES", || {
        agentctl_state("fleet-dispatch/passes.jsonl")
    })
}

/// The board upsert's lock: one filer reads the board and writes its rows at a time.
pub fn upsert_lock() -> String {
    env_or("BENCH_UPSERT_LOCK", || {
        agentctl_state("fleet-bench/board-upsert.lock")
    })
}

/// One JSON line per dispatch room read, beside the passes (fleet-dispatch room_record).
pub fn room_log() -> String {
    env_or("BENCH_ROOM_LOG", || {
        std::path::Path::new(&passes())
            .with_file_name("room.jsonl")
            .display()
            .to_string()
    })
}

/// The intake runner's agent-proof state: its hold and activity.log (pipeline/ingest.rs `intake`).
pub fn intake_dir() -> String {
    env_or("BENCH_INTAKE_DIR", || agentctl_state("inbox-triage"))
}

/// `${FLEET_DISPATCH_STATE:-$HOME/.local/state/agentctl/dispatch}`: this machine's dispatch state.
pub fn dispatch_state() -> String {
    agent_core::paths::home_state_dir("FLEET_DISPATCH_STATE", "agentctl/dispatch")
        .display()
        .to_string()
}

/// A recheck's start (`SENTINEL_RECHECK_AT`) when it is an epoch, else 0: a count from before it is
/// not reused.
pub fn recheck_at() -> i64 {
    env_epoch("SENTINEL_RECHECK_AT")
}

fn env_epoch(key: &str) -> i64 {
    std::env::var(key)
        .ok()
        .filter(|v| agent_core::digits(v))
        .and_then(|v| v.parse().ok())
        .unwrap_or(0)
}

/// The entry's `BOARD_SHIP_DAYS=7` (a plain assignment, so no env override).
pub const BOARD_SHIP_DAYS: &str = "7";

/// The entry's `DONE_KEYS_MODELS=...`: the fields the models report reads of the done items.
pub const DONE_KEYS_MODELS: &str = "agent,ask,branch,by,canary,cost_usd,effort,end_reason,finished,from,gateway_cost_usd,harness,lane,lane_run,mode,model,outcome,pr,prs,profile,project,queued,review,review_fix,row,session,sessions,size,slug,status,tags,trainee,type";

/// The entry's `DONE_KEYS_SIZES=...`: the fields the sizes read of the done items keeps.
pub const DONE_KEYS_SIZES: &str =
    "finished,queued,row,size,started,status,type,work_min,outcome,from,merged,project";

pub(super) fn home() -> String {
    agent_core::session::home().display().to_string()
}

/// `$NAME` when set and not empty, else `fallback` under `$HOME` (`${NAME:-$HOME/fallback}`).
fn xdg(name: &str, fallback: &str) -> String {
    std::env::var(name)
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| format!("{}/{fallback}", home()))
}

/// A [`FIXED`] number, else the environment's `key` when it is set and not empty, else its default; "" for a
/// key with none.
pub fn get(key: &str) -> String {
    if let Some((_, v)) = FIXED.iter().find(|(k, _)| *k == key) {
        return (*v).to_string();
    }
    // fleet_base::var: a test's held script sets a setting for its own thread
    if let Some(v) = Some(fleet_base::var(key)).filter(|v| !v.is_empty()) {
        return v;
    }
    DEFAULTS
        .iter()
        .chain(OWN_DEFAULTS)
        .chain(LIB_DEFAULTS)
        .find(|(k, _)| *k == key)
        .map(|(_, d)| *d)
        .map(|d| {
            d.replace(
                "${XDG_STATE_HOME:-$HOME/.local/state}",
                &xdg("XDG_STATE_HOME", ".local/state"),
            )
            .replace(
                "${XDG_CACHE_HOME:-$HOME/.cache}",
                &xdg("XDG_CACHE_HOME", ".cache"),
            )
            .replace("$HOME", &home())
            .replace("$PUB", &xdg("DOTFILES", ".dotfiles"))
            .replace("$PRIV", &xdg("DOTFILES_PRIVATE", ".dotfiles-private"))
            .replace("$BOARD_SHIP_DAYS", BOARD_SHIP_DAYS)
        })
        .unwrap_or_default()
}

/// A whole number setting; a value that is not one is the refusal the bash arithmetic gave.
pub fn whole(key: &str) -> Result<i64, String> {
    let v = get(key);
    v.trim()
        .parse()
        .map_err(|_| format!("{key} is {v:?}, not a whole number"))
}

/// The entry's FIX_SINCE: Sentinel's fix watermark (`SENTINEL_SINCE`) when it is an epoch, else 0.
pub fn fix_since() -> i64 {
    env_epoch("SENTINEL_SINCE")
}

/// The bench store (`FLEET_BENCH_DIR`, else `<store>/bench`): the progress samples and the estimates.
pub fn bench_dir() -> Result<PathBuf, String> {
    match std::env::var_os("FLEET_BENCH_DIR").filter(|v| !v.is_empty()) {
        Some(d) => Ok(PathBuf::from(d)),
        None => agent_core::store::dir("bench").map_err(|e| e.to_string()),
    }
}

/// The shepherd store (`FLEET_SHEPHERD_DIR`, else `<store>/shepherd`).
pub fn shepherd_dir() -> Result<PathBuf, String> {
    match std::env::var_os("FLEET_SHEPHERD_DIR").filter(|v| !v.is_empty()) {
        Some(d) => Ok(PathBuf::from(d)),
        None => agent_core::store::dir("shepherd").map_err(|e| e.to_string()),
    }
}

/// `BENCH_ESCAPE_DAYS`, else the window session-outcomes verifies a named fix in
/// (`SO_REWORK_VERIFY_DAYS`, 30): the days models' Escaped per landed covers.
pub fn escape_days() -> i64 {
    ["BENCH_ESCAPE_DAYS", "SO_REWORK_VERIFY_DAYS"]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(30)
}

/// `BENCH_CALLS`: the runner call ledger (`AGENTCTL_CALLS`, else the agentctl state's calls.jsonl).
pub fn calls() -> String {
    env_or("BENCH_CALLS", || {
        env_or("AGENTCTL_CALLS", || agentctl_state("calls.jsonl"))
    })
}

/// `BENCH_LANE_LOG`: model-lane's run log by its one-file path (read it with `lane_runs::read`).
pub fn lane_log() -> String {
    in_store("BENCH_LANE_LOG", "model-lane", "runs.jsonl")
}

/// model-lane's voids, beside the run log.
pub(super) fn lane_voids() -> String {
    Path::new(&lane_log())
        .with_file_name("voids.jsonl")
        .display()
        .to_string()
}

/// `BENCH_TOKENS_DIR`: the nightly token-usage snapshots.
pub(super) fn tokens_dir() -> Result<PathBuf, String> {
    match std::env::var_os("BENCH_TOKENS_DIR").filter(|v| !v.is_empty()) {
        Some(d) => Ok(PathBuf::from(d)),
        None => agent_core::store::dir("token-usage").map_err(|e| e.to_string()),
    }
}

/// `BENCH_CLASSES`: the file fleet-dispatch reads (`DISPATCH_CLASSES`); its idle_pool.pools are the
/// pools pool_busy_share reads.
pub fn classes() -> String {
    env_or("BENCH_CLASSES", || {
        env_or("DISPATCH_CLASSES", || {
            format!("{}/.config/fleet-dispatch/classes.json", home())
        })
    })
}

/// `BENCH_OUTCOMES_DIR`: the session-outcomes store.
pub fn outcomes_dir() -> Result<PathBuf, String> {
    match std::env::var_os("BENCH_OUTCOMES_DIR").filter(|v| !v.is_empty()) {
        Some(d) => Ok(PathBuf::from(d)),
        None => agent_core::store::dir("outcomes").map_err(|e| e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::own_reads;

    fn entry() -> String {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../fleet-bench/fleet-bench");
        std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
    }

    /// The text between `: "${KEY:=` and the `}"` that closes it, on the entry's line for KEY.
    fn entry_default(text: &str, key: &str) -> Option<String> {
        let head = format!(": \"${{{key}:=");
        let line = text.lines().find(|l| l.starts_with(&head))?;
        let rest = &line[head.len()..];
        Some(rest[..rest.find("}\"")?].to_string())
    }

    /// The settings made in this process that bash still reads too, each with the command it runs:
    /// the same read as the name in DEFAULTS. A setting not here has no line in the entry.
    const BASH_READS: &[(&str, &str)] = &[
        (
            "BENCH_HOLDS_CMD",
            "timeout 30 fleet-dispatch provider-holds",
        ),
        ("BENCH_ASKS_ALL_CMD", "agent-ask list --all"),
        (
            "BENCH_LESSONS_CMD",
            "agentctl-session-outcomes lessons --cached --json",
        ),
    ];

    #[test]
    fn the_defaults_are_the_bash_entrys() {
        let text = entry();
        for (key, default) in DEFAULTS {
            if own_reads::known(default) {
                let line = entry_default(&text, key);
                let own = BASH_READS.iter().find(|(k, _)| k == key);
                assert_eq!(
                    line.as_deref(),
                    own.map(|(_, l)| *l),
                    "{key}: bash's own read of it"
                );
                continue;
            }
            assert_eq!(
                entry_default(&text, key).as_deref(),
                Some(*default),
                "{key} differs from the bash entry's line"
            );
        }
        for (key, _) in OWN_DEFAULTS {
            assert!(
                !text.contains(&format!("{{{key}:")) && !text.contains(&format!("\n{key}=")),
                "{key}: a bash line sets it too"
            );
        }
        assert!(text.contains(&format!("\nBOARD_SHIP_DAYS={BOARD_SHIP_DAYS} ")));
        let crate_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let libs: Vec<String> = [
            "../../lib/board-keys.sh",
            "../../lib/triage-routes.sh",
            "../../lib/main-state.sh",
        ]
        .iter()
        .map(|f| std::fs::read_to_string(crate_dir.join(f)).unwrap())
        .collect();
        for (key, default) in LIB_DEFAULTS {
            let found: Vec<_> = libs.iter().filter_map(|t| entry_default(t, key)).collect();
            assert_eq!(
                found,
                [default.to_string()],
                "{key}: one lib line, with this default"
            );
        }
        assert!(text.contains(&format!("\nDONE_KEYS_SIZES={DONE_KEYS_SIZES}\n")));
        assert!(text.contains(&format!("\nDONE_KEYS_MODELS={DONE_KEYS_MODELS}\n")));
    }

    #[test]
    fn the_fixed_values_have_no_switch() {
        let text = entry();
        for (key, value) in FIXED {
            assert_eq!(entry_default(&text, key), None, "{key} is a switch again");
            let head = format!("{key}=");
            if let Some(line) = text.lines().find_map(|l| l.strip_prefix(&head)) {
                assert_eq!(line.split_whitespace().next(), Some(*value), "{key}");
            }
        }
        let script = fleet_base::test_util::calls::Script::new();
        script.env("INFLOW_DAYS", "99");
        assert_eq!(get("INFLOW_DAYS"), "14");
        drop(script);
        assert_eq!(
            whole("BENCH_WINDOW_H"),
            Ok(fleet_store::queue::requests::WINDOW_H)
        );
    }

    #[test]
    fn an_empty_value_reads_as_unset_and_a_default_expands() {
        let script = fleet_base::test_util::calls::Script::new();
        script.env("BENCH_UNIT_TEST_QUEUE_DAYS", "");
        assert_eq!(get("BENCH_UNIT_TEST_QUEUE_DAYS"), "");
        assert_eq!(get("BENCH_QUEUE_DAYS"), "7");
        assert!(get("KPI_THRESHOLDS").ends_with("/.config/agentctl/kpi-thresholds"));
        assert!(get("BENCH_BOARD_CMD").ends_with("--done-days 7"));
        assert!(get("BENCH_CHURN_MERGES_CMD").starts_with("git -C /"));
        assert_eq!(whole("BENCH_SIZES_MIN"), Ok(10));
    }
}
