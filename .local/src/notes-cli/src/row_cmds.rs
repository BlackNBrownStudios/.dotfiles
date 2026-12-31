//! the ptask, row and knowledge subcommand handlers

use super::*;
use crate::agent_sheet::Lane;
use crate::cli::{DomainCmd, KnowledgeCmd, PtaskCmd, RowCmd, TagArgs};
use crate::project_tasks::Pick;
use agent_core::cli::Logger;
use anyhow::bail;
use config::Profile;

/// `notes row parse|types|id` ([`row_cmd`]) is one of them.
/// The commands that need no profile, run before one is resolved: the row grammar (agent-queue
/// and the triage prompts call it where none may resolve) and weighing rows from stdin (day-log
/// runs it over the notes history).
pub(super) fn profile_free(cmd: &Cmd) -> Option<Result<()>> {
    match cmd {
        Cmd::Row { sub } => Some(row_cmd(sub)),
        Cmd::Board { weigh: true, .. } => Some(read_stdin().and_then(|s| board::print_weigh(&s))),
        _ => None,
    }
}

pub(super) fn row_cmd(sub: &RowCmd) -> Result<()> {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    match sub {
        RowCmd::Parse => {
            each_stdin_line(|line| writeln!(out, "{}", projects::row_parse_tsv(line)))?
        }
        RowCmd::Id => each_stdin_line(|line| match md::row_id(line) {
            Some(id) => writeln!(out, "{id}"),
            None => Ok(()),
        })?,
        RowCmd::Types => writeln!(
            out,
            "{}",
            projects::filer_types().collect::<Vec<_>>().join(" ")
        )?,
    }
    Ok(())
}

/// Each stdin line, its newline cut, to `f`: read as bytes, so a line that is not UTF-8 is still
/// one line, lossily decoded, instead of failing the rest.
fn each_stdin_line(mut f: impl FnMut(&str) -> std::io::Result<()>) -> Result<()> {
    use std::io::BufRead;
    let mut stdin = std::io::stdin().lock();
    let mut buf = Vec::new();
    while stdin.read_until(b'\n', &mut buf)? > 0 {
        let line = String::from_utf8_lossy(&buf);
        f(line.strip_suffix('\n').unwrap_or(&line))?;
        buf.clear();
    }
    Ok(())
}

/// Days one per line, or as a JSON array of strings.
fn print_days(days: &[chrono::NaiveDate], json: bool) -> Result<()> {
    let days: Vec<String> = days.iter().map(|d| d.to_string()).collect();
    if json {
        println!("{}", serde_json::to_string(&days)?);
    } else {
        days.iter().for_each(|d| println!("{d}"));
    }
    Ok(())
}

/// `notes knowledge ...`.
pub(super) fn knowledge_cmd(prof: &Profile, log: &Logger, sub: KnowledgeCmd) -> Result<i32> {
    Ok(match sub {
        KnowledgeCmd::Read(cmd) => knowledge_read::run(prof, cmd)?,
        KnowledgeCmd::Init { force } => {
            knowledge::init(prof, log, force)?;
            0
        }
        KnowledgeCmd::Due { n } => {
            for path in knowledge::due(prof, n)? {
                println!("{path}");
            }
            0
        }
        KnowledgeCmd::Apply {
            file,
            started,
            dry_run,
            gate,
            retired,
        } => {
            let gate = gate.as_deref().map(knowledge_gate::load).transpose()?;
            let gone = knowledge_retired::load(retired.as_deref())?;
            knowledge::apply(prof, log, &file, started, dry_run, gate.as_ref(), &gone)?;
            0
        }
        KnowledgeCmd::Gate { date, out } => {
            knowledge_gate::run(prof, &date, &out, &read_stdin()?)?;
            0
        }
        KnowledgeCmd::Pending {
            json,
            backfill,
            today,
        } => {
            let today = today.unwrap_or_else(|| chrono::Local::now().date_naive());
            let days = if backfill {
                knowledge::backfill(prof)
            } else {
                knowledge::pending(prof, today)
            };
            print_days(&days, json)?;
            0
        }
        KnowledgeCmd::RepoPending { limit } => {
            knowledge_repo::run(prof, limit)?;
            0
        }
        KnowledgeCmd::Trace { target, json } => {
            knowledge::trace(prof, &target, chrono::Local::now().date_naive(), json)?
        }
        KnowledgeCmd::Lint { json, retired } => {
            knowledge_lint::run(prof, json, &knowledge_retired::load(retired.as_deref())?)?;
            0
        }
        KnowledgeCmd::Mv {
            from,
            to,
            merged,
            map,
            dry_run,
        } => {
            let moves = match (map, from, to) {
                (Some(f), _, _) => knowledge_mv::parse_map(&std::fs::read_to_string(&f)?)?,
                (None, Some(a), Some(b)) => vec![knowledge_mv::single(&a, &b, merged)?],
                _ => anyhow::bail!("give FROM TO, or --map FILE"),
            };
            let o = knowledge_mv::run(prof, log, &moves, dry_run)?;
            knowledge_mv::print(&o, dry_run);
            0
        }
        KnowledgeCmd::Domain {
            sub:
                DomainCmd::Add {
                    id,
                    is,
                    aliases,
                    canonical,
                },
        } => {
            let d = knowledge_registry::Domain {
                id,
                is,
                aliases,
                canonical,
                repo_docs: Vec::new(),
            };
            let today = chrono::Local::now().date_naive();
            for f in knowledge_registry::add(prof, log, d, today)? {
                println!("{}", f.display());
            }
            0
        }
    })
}

/// `ptask reopen`, and with `--drop-hold` the reopened row's `#at/` gates off.
pub(super) fn ptask_reopen(
    prof: &config::Profile,
    log: &Logger,
    name: &str,
    cmd: PtaskCmd,
    lane: Lane,
) -> Result<i32> {
    let PtaskCmd::Reopen { why, drop_hold, id } = cmd else {
        unreachable!("ptask_reopen takes a reopen");
    };
    let code = project_tasks::reopen(prof, log, name, &id, &why, lane)?;
    if drop_hold && code == 0 {
        project_tasks::drop_holds(prof, log, name, &id, &why)?;
    }
    Ok(code)
}

/// `ptask done` and `ptask drop`: close the row the query names, settling its open children
/// (`--children`, and a dup's children move under the row it duplicates).
pub(super) fn ptask_close(
    prof: &config::Profile,
    log: &Logger,
    name: &str,
    pick: &dyn Fn(&[String]) -> Result<Pick>,
    cmd: PtaskCmd,
    lane: Lane,
) -> Result<i32> {
    match cmd {
        PtaskCmd::Done {
            proof,
            unverified,
            on,
            children,
            query,
        } => project_tasks::done(
            prof,
            log,
            name,
            &pick(&query)?,
            proof.as_deref(),
            unverified.as_deref(),
            on.as_deref(),
            lane,
            children.as_ref(),
        ),
        PtaskCmd::Drop {
            why,
            dup,
            children,
            query,
        } => project_tasks::drop(
            prof,
            log,
            name,
            &pick(&query)?,
            why.as_deref(),
            dup.as_deref(),
            lane,
            children.as_ref(),
        ),
        _ => bail!("ptask_close takes done and drop only"),
    }
}

#[allow(clippy::too_many_arguments)]
/// `ptask tag`: its `--add` tags plus `--why`'s reason and priority, then the retag.
pub(super) fn ptask_tag(
    prof: &config::Profile,
    log: &Logger,
    name: &str,
    pick: &Pick,
    t: TagArgs,
    lane: Lane,
    writer: &project_tasks::Writer,
) -> Result<i32> {
    let add = reasons::tag_adds(t.add, t.why.as_deref())?;
    project_tasks::tag(prof, log, name, pick, &add, &t.remove, lane, writer)
}

/// All of stdin as text, for the commands that take their body there.
/// The row an `add` verb writes: its text with the reason and owner tags, its details and aim,
/// and this process's writer. None for any other verb.
struct AddRow {
    text: String,
    detail: Vec<String>,
    to: Option<String>,
    want: Option<String>,
    writer: project_tasks::Writer,
}

fn add_row(add: &PtaskCmd, owner: Option<Lane>) -> Result<Option<AddRow>> {
    let PtaskCmd::Add {
        to,
        detail,
        want,
        origin,
        why,
        key,
        board_only,
        cause,
        pr,
        text,
    } = add
    else {
        return Ok(None);
    };
    Ok(Some(AddRow {
        text: crate::agent_sheet::with_owner(&reasons::add_text(text, why.as_deref())?, owner)?,
        detail: detail.clone(),
        to: to.clone(),
        want: want.clone(),
        writer: project_tasks::Writer::from_env(origin.as_deref())
            .keyed(key.clone())
            .board_only(*board_only)
            .caused(cause.as_deref())?
            .cause_door(origin.as_deref())?
            .for_pr(pr.as_deref())?,
    }))
}

/// `notes ptask <name> add ...`: the row as its flags give it, written by this process's writer.
pub(super) fn ptask_add(
    prof: &config::Profile,
    log: &Logger,
    name: &str,
    lane: Lane,
    owner: Option<Lane>,
    add: PtaskCmd,
) -> Result<i32> {
    let r = add_row(&add, owner)?.expect("ptask_add takes the add verb only");
    let (to, want) = (r.to.as_deref(), r.want.as_deref());
    project_tasks::add(
        prof, log, name, &r.text, &r.detail, to, want, lane, &r.writer,
    )
}

/// A human-lane `decide(` row from an automated writer is an ask (`project_tasks::decision`), by
/// `add` or by triage's `file` of an inbox line: Some(exit) once posted, None for any other verb or
/// row. It runs before the ptask lock, which the `agent-ask` it calls may need through
/// `notes ptask add`.
pub(super) fn ptask_decision(
    prof: &Profile,
    log: &Logger,
    name: &str,
    lane: Lane,
    owner: Option<Lane>,
    exact: bool,
    sub: &Option<PtaskCmd>,
) -> Result<Option<i32>> {
    if let Some(PtaskCmd::File {
        rows,
        dup: None,
        project,
        detail,
        query,
        ..
    }) = sub
    {
        // One row, `--as` or the line as written; a split of a pile meets the door in `file`.
        if rows.len() > 1 {
            return Ok(None);
        }
        return project_tasks::file_decision(
            prof,
            log,
            project_tasks::ASK_RUNNER,
            name,
            &Pick::line(&query.join(" "), exact)?,
            project.as_deref(),
            rows.first().map(String::as_str),
            detail,
            lane,
            &project_tasks::Writer::from_env(None),
        );
    }
    let Some(r) = sub
        .as_ref()
        .map(|s| add_row(s, owner))
        .transpose()?
        .flatten()
    else {
        return Ok(None);
    };
    let (to, want) = (r.to.as_deref(), r.want.as_deref());
    let ask = project_tasks::ask_if_decision;
    ask(
        project_tasks::ASK_RUNNER,
        log,
        name,
        &r.text,
        &r.detail,
        to,
        want,
        lane,
        &r.writer,
    )
}

/// `notes ptask <name> move <query> (--to vX.Y.Z | --project <dest> [--to vX.Y.Z] [--children drop|ID])`.
#[allow(clippy::too_many_arguments)]
pub(super) fn ptask_move(
    prof: &config::Profile,
    log: &Logger,
    name: &str,
    pick: &Pick,
    to: Option<String>,
    project: Option<String>,
    lane: Lane,
    writer: &project_tasks::Writer,
    children: Option<&project_tasks::Children>,
) -> Result<i32> {
    match (project, to) {
        (Some(dest), to) => {
            let rc = project_tasks::move_to_project(
                prof,
                log,
                name,
                &dest,
                pick,
                to.as_deref(),
                lane,
                writer,
                children,
            )?;
            if rc == 0 {
                lab_refresh::kick();
            }
            Ok(rc)
        }
        // clap's `required_unless_present` guarantees --to here.
        (None, Some(to)) => project_tasks::move_task(prof, log, name, pick, &to, lane, writer),
        (None, None) => unreachable!("clap requires --to without --project"),
    }
}
