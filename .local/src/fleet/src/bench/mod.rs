//! fleet-bench: its verbs (`main`), its store ops (`fleet-bench store <op>`, cli), and its JSON reads in
//! hub-core's own process (hub). All of it reads and writes through `fleet_base::stream`.

pub mod board;
pub(crate) mod causes;
pub mod chain;
pub mod chain_local;
pub mod chain_view;
pub mod churn;
pub mod cli;
mod comeback;
pub mod dry;
pub mod epic_idle;
pub mod epic_projects;
pub mod epics;
pub mod epics_view;
pub mod events;
pub mod findings;
pub mod findings_text;
pub mod flow;
pub mod flow_verbs;
pub mod holds;
pub mod hub;
pub mod inflow;
pub mod items;
pub mod kpi;
pub mod kpi_logs;
pub mod kpi_why;
pub mod landed;
pub mod landed_named;
pub mod lead;
pub mod ledger;
pub mod live;
pub mod merges;
pub mod models;
pub mod native;
pub mod notes;
pub mod oldest_request;
pub mod orphans;
pub mod outcomes;
pub mod own_reads;
pub mod pipeline;
pub mod prio;
pub mod progress;
pub mod prom;
pub mod prs;
pub mod prs_view;
pub mod queue;
pub mod ready;
pub mod reds;
pub mod reds_ops;
pub mod review;
pub mod rollup;
pub mod routes;
pub mod rules;
pub mod rules_source;
pub mod sample;
pub mod scorecard;
pub mod sizes;
pub mod skills;
pub mod sources;
pub mod sources_read;
pub mod throughput;
pub mod throughput_view;
pub mod tokens;
pub mod triage;
pub mod unrecorded;
pub mod vals;
pub mod verbs;
pub mod waits;
pub mod watch;
pub mod worktrees;

/// A reader's result: its value, or why jq would have failed.
pub(crate) type R<T> = Result<T, String>;

/// fleet-bench itself, `fleet-bench <args>`, as an exit code: `store <op>` (cli), a verb of `verbs` or
/// `native`, or the usage (usage.txt), on stderr with code 2 when `args` name neither.
pub fn main(args: &[String]) -> i32 {
    const USAGE: &str = include_str!("usage.txt");
    let (word, rest) = match args.split_first() {
        Some((word, rest)) => (word.as_str(), rest),
        None => ("", args),
    };
    match word {
        "store" => return cli::run(rest),
        "-h" | "--help" => {
            fleet_base::stream::out_text(USAGE);
            return 0;
        }
        _ => {}
    }
    match verbs::VERBS
        .iter()
        .chain(native::VERBS)
        .find(|(name, _)| *name == word)
    {
        Some((_, verb)) => verb(rest),
        None => {
            fleet_base::stream::err(USAGE);
            2
        }
    }
}
