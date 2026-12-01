//! the ptask, row, knowledge and playtest subcommand handlers

use super::*;
use config::Profile;
use logging::Logger;

/// `--game` and `--pr` belong to the playtest sheet's add; anywhere else they are refused.
pub(super) fn refuse_playtest_flags(game: Option<&String>, pr: Option<&u64>) -> Result<()> {
    if game.is_some() || pr.is_some() {
        bail!("--game and --pr only apply with --playtest");
    }
    Ok(())
}

/// The four verbs `ptask --playtest` takes. Everything else acts on releases, which playtest.md
/// does not have, so it is refused rather than run against the sheet.
pub(super) fn playtest_op(sub: Option<PtaskCmd>, exact: bool) -> Result<playtest::Op> {
    Ok(match sub {
        None
        | Some(PtaskCmd::List {
            version: None,
            all: false,
        }) => playtest::Op::List,
        Some(PtaskCmd::Add {
            to: None,
            game,
            pr,
            detail,
            want: None,
            origin: None,
            checked,
            why: None,
            key: None,
            text,
        }) if detail.is_empty() && checked.is_empty() => playtest::Op::Add {
            game,
            pr,
            text: text.join(" "),
        },
        Some(PtaskCmd::Done {
            children: Some(_), ..
        })
        | Some(PtaskCmd::Drop {
            children: Some(_), ..
        }) => bail!("--playtest rows have no children: drop --children"),
        Some(PtaskCmd::Done { on: Some(_), .. }) => {
            bail!("--playtest done takes no --on: a playtest row closes today")
        }
        Some(PtaskCmd::Done {
            proof,
            unverified,
            query,
            ..
        }) => playtest::Op::Done {
            proof,
            unverified,
            pick: Pick::new(&query.join(" "), exact)?,
        },
        Some(PtaskCmd::Drop {
            why, dup, query, ..
        }) => playtest::Op::Drop {
            stamp: project_tasks::drop_stamp(why.as_deref(), dup.as_deref())?,
            pick: Pick::new(&query.join(" "), exact)?,
        },
        _ => bail!(
            "--playtest takes list, add, done and drop only (no releases or details: no --to, --version, --all or --detail)"
        ),
    })
}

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

/// `notes knowledge ...`.
pub(super) fn knowledge_cmd(prof: &Profile, log: &Logger, sub: KnowledgeCmd) -> Result<i32> {
    Ok(match sub {
        KnowledgeCmd::Init { force } => {
            knowledge::init(prof, log, force)?;
            0
        }
        KnowledgeCmd::Due { n } => {
            for path in knowledge::due(prof, n) {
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
            if json {
                let days: Vec<String> = days.iter().map(|d| d.to_string()).collect();
                println!("{}", serde_json::to_string(&days)?);
            } else {
                for d in days {
                    println!("{d}");
                }
            }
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

/// `ptask done` and `ptask drop`: close the row the query names, settling its open children
/// (`--children`, and a dup's children move under the row it duplicates).
pub(super) fn ptask_close(
    prof: &config::Profile,
    log: &logging::Logger,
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
    log: &logging::Logger,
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
/// `notes ptask <name> add ...`: the row as its flags give it, written by this process's writer.
pub(super) fn ptask_add(
    prof: &config::Profile,
    log: &logging::Logger,
    name: &str,
    lane: Lane,
    add: PtaskCmd,
) -> Result<i32> {
    let PtaskCmd::Add {
        to,
        game,
        pr,
        detail,
        want,
        origin,
        checked,
        why,
        key,
        text,
    } = add
    else {
        unreachable!("ptask_add takes the add verb only");
    };
    refuse_playtest_flags(game.as_ref(), pr.as_ref())?;
    project_tasks::add(
        prof,
        log,
        name,
        &reasons::add_text(&text, why.as_deref())?,
        &detail,
        to.as_deref(),
        want.as_deref(),
        lane,
        &project_tasks::Writer::from_env(origin.as_deref(), checked).keyed(key),
    )
}

/// `notes ptask <name> move <query> (--to vX.Y.Z | --project <dest> [--to vX.Y.Z] [--children drop|ID])`.
#[allow(clippy::too_many_arguments)]
pub(super) fn ptask_move(
    prof: &config::Profile,
    log: &logging::Logger,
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
