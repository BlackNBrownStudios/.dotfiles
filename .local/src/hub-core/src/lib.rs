//! What the hub boards read and the session actions they offer, shared by agent-web and the
//! hub TUI so the two surfaces cannot disagree. Everything here is synchronous and shells out
//! to the tools that own the data (curl for Prometheus, systemctl and journalctl, gh,
//! claude-acct, agent-queue, tmux); an async caller wraps it in `spawn_blocking`.
// The dead-code gate rustc can run: tests/rust.sh's clippy -D warnings fails on a dependency this crate never uses.
#![warn(unused_crate_dependencies)]
#![cfg_attr(
    test,
    allow(
        dead_code_pub_in_binary,
        reason = "a library's test build is an executable, where a pub item no test calls would be reported"
    )
)]

// fleet comes in without its `front` feature, whose build embeds a hash of every fleet bash tool:
// with it, each bash edit rebuilds this crate, hub-tui and agent-web on every host.
const _: () = assert!(
    !fleet_tools::front::FRONT,
    "fleet's `front` feature is on in hub-core's build: keep `default-features = false` on fleet-tools"
);

pub mod action_table;
pub mod actions;
pub mod agent_lanes;
pub mod alertmanager;
pub mod alerts;
pub mod app_flags;
pub mod app_status;
pub mod areas;
pub mod artifact_store;
pub mod audit;
pub mod bar;
pub mod board_flow;
pub mod boards;
pub mod briefing;
pub mod budget;
pub mod builds;
pub mod burn;
pub mod capacity;
pub mod cards;
pub mod cases;
pub mod chain;
pub mod changes;
pub mod ci;
pub mod class_history;
pub mod conversation;
pub mod costs;
pub mod count_line;
pub mod day;
pub mod deliverables;
pub mod departments;
pub mod dispatch_now;
pub mod dispatch_snapshot;
pub mod display;
pub mod epics;
pub mod factory;
pub mod fix_owner;
pub mod flake;
pub mod flake_read;
pub mod flake_watch;
pub mod fleet;
pub mod fleet_cost;
pub mod fleet_switch;
pub mod flow;
pub mod focus;
pub mod gateway;
pub mod holder;
pub mod holds;
pub mod home;
pub mod home_view;
pub mod host_history;
pub mod host_now;
pub mod infra;
pub mod intake;
pub mod intake_dropped;
pub mod intake_review;
pub mod intake_trace;
pub mod item_history;
pub mod job_archive;
pub mod jobpods;
pub mod jobs;
pub mod jsonl;
pub mod junit;
pub mod kept;
pub mod kube_proxy;
pub mod lanes;
pub mod layout;
pub mod links;
pub mod log_bench;
pub mod machine_page;
pub mod machines;
pub mod main_green;
pub mod money;
pub mod opening;
pub mod outbound;
pub mod outbox;
pub mod outcomes;
pub mod page;
pub mod pager;
pub mod parked_asks;
pub mod pass_health;
pub mod phone;
pub mod pipeline;
pub mod pipelines;
pub mod plans;
pub mod pool_page;
pub mod project_lists;
pub mod project_releases;
pub mod project_sprints;
pub mod projects;
pub mod prom;
pub mod proposals;
pub mod providers;
pub mod quarantine;
pub mod queue;
pub mod queue_verdict;
pub mod reading;
pub mod red_main;
pub mod reds;
pub mod release_graph;
pub mod release_lists;
pub mod release_page;
pub mod releases;
pub mod reports;
pub mod run_detail;
pub mod run_page;
pub mod schedules;
pub mod scorecard;
pub mod sections;
pub mod service_cpu;
pub mod session_actions;
pub mod session_page;
pub mod session_table;
pub mod settings;
pub mod settings_live;
pub mod settings_page;
pub mod settings_rows;
pub mod settings_view;
pub mod sheet_view;
pub mod shepherd;
pub mod signals;
pub mod sites;
pub mod space;
pub mod spend_history;
pub mod spend_work;
pub mod sprint_page;
pub mod stage_switch;
pub mod stages;
pub mod table;
pub mod task_page;
pub mod tasks;
pub mod text;
pub mod timeline;
pub mod tokens;
pub mod transcript;
pub mod unit_exits;
pub mod version_page;
pub mod view;
pub mod vitals;
pub mod vocab;
pub mod widget_doc;
pub mod workload;
pub mod worklog;

/// `v` writes, reads back equal to itself and writes the same JSON: what agent-web needs of a
/// cache it loads after a restart (`agent-web/src/cache/kept.rs` refuses one that reads back
/// different). The equality catches a field the JSON leaves out, which the JSON check cannot.
#[cfg(test)]
pub(crate) fn assert_reads_back<T>(v: &T)
where
    T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
{
    let wrote = serde_json::to_value(v).expect("writes");
    let back: T =
        serde_json::from_value(wrote.clone()).unwrap_or_else(|e| panic!("reads back: {e}"));
    assert_eq!(serde_json::to_value(&back).expect("writes again"), wrote);
    assert_eq!(&back, v, "reads back whole");
}

#[cfg(test)]
mod readme {
    use std::collections::BTreeSet;

    /// The `pub mod` names in a lib.rs source.
    fn modules(lib: &str) -> BTreeSet<String> {
        lib.lines()
            .filter_map(|l| l.strip_prefix("pub mod ")?.strip_suffix(';'))
            .map(str::to_string)
            .collect()
    }

    /// The backticked names in the Modules column of the README's `## Module map` table.
    fn mapped(readme: &str) -> BTreeSet<String> {
        let map = readme.split_once("## Module map").map_or("", |(_, t)| t);
        map.lines()
            .filter(|l| l.starts_with("| ") && !l.starts_with("| Part "))
            .filter_map(|l| l.split('|').nth(2))
            .flat_map(|c| c.split('`').skip(1).step_by(2))
            .map(str::to_string)
            .collect()
    }

    /// (in lib.rs and not the map, in the map and not lib.rs)
    fn gaps(lib: &str, readme: &str) -> (Vec<String>, Vec<String>) {
        let (m, r) = (modules(lib), mapped(readme));
        (
            m.difference(&r).cloned().collect(),
            r.difference(&m).cloned().collect(),
        )
    }

    #[test]
    fn readme_names_every_module() {
        let (missing, extra) = gaps(include_str!("lib.rs"), include_str!("../README.md"));
        assert!(
            missing.is_empty(),
            "modules with no README.md Module map cell: {missing:?}"
        );
        assert!(
            extra.is_empty(),
            "README.md Module map names no module: {extra:?}"
        );
    }

    #[test]
    fn readme_gaps_report_a_new_module_and_a_stale_name() {
        let lib = "pub mod queue;\npub mod fresh;\n";
        let readme =
            "# x\n\n## Module map\n\n| Part | Modules |\n|---|---|\n| Queue | `queue`, `gone` |\n";
        assert_eq!(
            gaps(lib, readme),
            (vec!["fresh".to_string()], vec!["gone".to_string()])
        );
    }
}
