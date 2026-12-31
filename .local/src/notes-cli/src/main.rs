//! `notes` — a single, profile-aware binary that owns all journal + zettelkasten
//! logic for the `~/.notes` vault. The git/MQTT sync layer lives elsewhere (shell);
//! this tool only reads and writes note files.
//!
//! Everything here is pure Rust (chrono for dates) so behaviour is identical on
//! macOS and Linux — no GNU-vs-BSD `date`/`sed`/`stat` divergence.
// The dead-code gate rustc can run (ar-10441): tests/rust.sh's clippy -D warnings fails on a dependency this crate never uses,
// and on a pub item only tests call (a bin exports nothing, so pub hides no caller).
#![warn(unused_crate_dependencies, dead_code_pub_in_binary)]

mod admission;
mod agent_sheet;
mod archive;
mod at_gate;
mod backfill;
mod backlog;
mod board;
mod cli;
mod comms;
mod config;
mod daily;
mod dispatch;
mod dispatch_hold;
mod doctor;
mod epics;
mod find;
mod focus;
mod focus_move;
mod focus_sweep;
mod gate;
mod headings;
mod history;
mod improve;
mod inbox;
mod inbox_cmd;
mod index;
mod ingest;
mod ingest_cmd;
mod intake_ledger;
mod knowledge;
mod knowledge_gate;
mod knowledge_hubs;
mod knowledge_lint;
mod knowledge_mv;
mod knowledge_read;
mod knowledge_registry;
mod knowledge_repo;
mod knowledge_retired;
mod lab_refresh;
mod line_store;
mod live_plans;
mod meeting;
mod outbox;
mod outbox_cmd;
mod phone;
mod project_space;
mod project_sweep;
mod project_tasks;
mod projects;
mod propose;
mod rank;
mod reasons;
mod report;
mod sheet;
mod shipped;
mod show;
mod split_phase;
mod stages;
mod standing;
mod status;
mod steps;
mod summarize;
mod sweep;
mod tags;
mod triage;
mod waiting;
mod window;
mod zettel;

use agent_core::md;
use anyhow::Result;
use clap::Parser;
use cli::{Cli, Cmd};

mod row_cmds;
use row_cmds::*;

fn read_stdin() -> Result<String> {
    let mut text = String::new();
    std::io::Read::read_to_string(&mut std::io::stdin(), &mut text)?;
    Ok(text)
}

/// The nightly `notes summarize`: the day's summary, then the report archive (no new timer).
/// Both run, so a day with no note to summarize still archives.
fn summarize_nightly(
    prof: &config::Profile,
    log: &agent_core::cli::Logger,
    date: Option<&str>,
    force: bool,
) -> Result<()> {
    let summarized = summarize::run(prof, log, date, force);
    let archived = report::archive_today(prof, log, false);
    summarized?;
    archived.map(|_| ())
}

fn main() -> Result<()> {
    agent_core::cli::reset_sigpipe();
    let cli = Cli::parse();
    if let Cmd::InboxTriage(a) = &cli.cmd {
        std::process::exit(triage::run(a));
    }
    if let Cmd::InboxPlan(a) = &cli.cmd {
        std::process::exit(triage::plan::run(a));
    }
    if let Some(done) = profile_free(&cli.cmd) {
        return done;
    }
    let prof = config::resolve(cli.profile.as_deref())?;
    let log = agent_core::cli::Logger::new(prof.log_file.clone(), cli.verbose);

    let code = dispatch::cmd_dispatch(&prof, &log, cli.cmd)?;

    std::process::exit(code);
}

#[cfg(test)]
#[path = "../tests/support/exec_stub.rs"]
mod exec_stub;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_parses_after_the_verb() {
        let after = [
            "notes", "ptask", "demo", "reopen", "--owner", "agent", "--why", "x", "dm-1",
        ];
        assert!(Cli::try_parse_from(after).is_ok());
    }

    #[test]
    fn the_agent_flag_is_gone() {
        let old = ["notes", "ptask", "demo", "--agent", "list"];
        assert!(Cli::try_parse_from(old).is_err());
    }
}
