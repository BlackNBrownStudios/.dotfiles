//! `notes` command dispatch: one `cmd_*` handler per subcommand, so `main` only parses, resolves
//! the profile and exits with the handler's code. A handler returns the process exit code.

use crate::agent_sheet::Lane;
use crate::project_tasks::Pick;
use crate::{
    archive, backfill, backlog, board, clickup, comms, config, daily, doctor, find, focus,
    focus_move, focus_sweep, improve, inbox, index, ingest, lab_refresh, meeting, outbox, phone,
    project_space, project_tasks, projects, propose, report, shipped, show, standing, steps, tags,
    zettel,
};
use crate::{
    ptask_add, ptask_close, ptask_move, ptask_tag, read_stdin, summarize_nightly, ClickupCmd, Cmd,
    CommsCmd, FocusCmd, InboxCmd, MeetingCmd, OutboxCmd, ProjectsArgs, PtaskCmd, PtaskInboxCmd,
    ZettelCmd,
};
use anyhow::{bail, Result};

type Prof = config::Profile;
type Log = agent_core::cli::Logger;

/// What a ptask verb on one sheet needs: where it writes, who writes, and how a query finds a row.
struct PtaskCtx<'a> {
    prof: &'a Prof,
    log: &'a Log,
    name: &'a str,
    lane: Lane,
    owner: Option<Lane>,
    exact: bool,
    pick: &'a dyn Fn(&[String]) -> Result<Pick>,
    writer: &'a project_tasks::Writer,
}

/// Run one parsed command against the resolved profile and return its exit code.
pub fn cmd_dispatch(prof: &Prof, log: &Log, cmd: Cmd) -> Result<i32> {
    Ok(match cmd {
        Cmd::Today { all } => cmd_today(prof, log, all)?,
        Cmd::Show { target, json } => show::run(prof, &target, json)?,
        Cmd::Put { target, base } => show::put(prof, log, &target, &base, &read_stdin()?)?,
        Cmd::Path { target } => cmd_path(prof, &target),
        Cmd::LinkRefs => daily::link_refs(prof, log).map(|()| 0)?,
        Cmd::Report { sub } => report::run(prof, log, sub)?,
        Cmd::Summarize { date, force } => {
            summarize_nightly(prof, log, date.as_deref(), force)?;
            0
        }
        Cmd::Archive {
            month,
            dry_run,
            backfill,
        } => {
            archive::run(prof, log, month.as_deref(), dry_run, backfill)?;
            0
        }
        Cmd::Backlog { name, add, task } => {
            backlog::run(prof, log, &name, add, task.as_deref())?;
            0
        }
        Cmd::Focus { all, sub } => cmd_focus(prof, log, all, sub)?,
        Cmd::Ptask {
            name,
            owner,
            exact,
            sub,
            ..
        } => cmd_ptask(prof, log, &name, owner, exact, sub)?,
        cmd @ Cmd::Board { .. } => cmd_board(log, cmd)?,
        Cmd::Outbox { sub } => cmd_outbox(prof, log, sub)?,
        cmd @ Cmd::Log { .. } => cmd_log(prof, cmd)?,
        Cmd::Phone { sub } => phone::run(prof, log, sub)?,
        Cmd::Improve(a) => improve::run(prof, log, a)?,
        Cmd::Ingest { sub } => crate::ingest_sub(prof, log, sub)?,
        Cmd::Inbox { sub } => cmd_inbox(prof, log, sub)?,
        Cmd::Knowledge { sub } => crate::knowledge_cmd(prof, log, sub)?,
        Cmd::Zettel { sub } => match sub {
            ZettelCmd::New { title } => {
                zettel::new_note(prof, log, &title.join(" "))?;
                0
            }
        },
        Cmd::Meeting { sub } => match sub {
            MeetingCmd::New { title } => {
                meeting::new_note(prof, log, &title.join(" "))?;
                0
            }
        },
        Cmd::Index { rebuild } => {
            index::run(prof, log, rebuild)?;
            0
        }
        Cmd::Tags { name, kind } => {
            match name {
                Some(n) => tags::show(prof, &n)?,
                None => tags::list(prof, kind)?,
            }
            0
        }
        Cmd::Find {
            query,
            limit,
            json,
            eval,
        } => {
            match eval {
                Some(f) => find::run_eval(prof, &f)?,
                None => find::run(prof, &query.join(" "), limit, json)?,
            }
            0
        }
        Cmd::Projects(a) => cmd_projects(prof, log, a)?,
        Cmd::Comms { sub } => cmd_comms(prof, log, sub)?,
        Cmd::Row { .. } => unreachable!("handled before the profile resolves"),
        Cmd::Clickup { sub } => match sub {
            ClickupCmd::Sync => clickup::sync(prof, log)?,
            ClickupCmd::Push => clickup::push(prof, log)?,
        },
        Cmd::SheetSweep {
            path,
            stdin,
            layout_only,
            dry_run,
        } => project_tasks::sheet_sweep(&path, stdin, layout_only, dry_run)?,
        Cmd::Doctor { untyped: true, .. } => doctor::untyped()?,
        Cmd::Doctor { projects: true, .. } => doctor::projects()?,
        Cmd::Doctor {
            projects: false, ..
        } => doctor::run(prof, log)?,
        Cmd::Config {
            profiles,
            machine_profile,
        } => cmd_config(prof, profiles, machine_profile)?,
    })
}

/// `notes today [--all]`.
fn cmd_today(prof: &Prof, log: &Log, all: bool) -> Result<i32> {
    if all {
        // The daily note is per-profile and `focus --all` only reads notes that
        // already EXIST, so on a fresh day an uncreated profile silently reads
        // as zero in a cross-profile cockpit. Bootstrap every profile so each
        // lane's Focus carries forward. One bad profile warns, never aborts.
        for name in config::all_profile_names()? {
            match config::resolve(Some(&name)) {
                Ok(p) => {
                    if let Err(e) = daily::run(&p, log) {
                        log.warn("today", &format!("{name}: {e}"));
                    }
                }
                Err(e) => log.warn("today", &format!("{name}: {e}")),
            }
        }
    } else {
        daily::run(prof, log)?;
    }
    Ok(0)
}

/// `notes path <target>`: a resolved path, or exit 2 for a target it does not know.
fn cmd_path(prof: &Prof, target: &str) -> i32 {
    match daily::resolve_path(prof, target) {
        Some(path) => {
            println!("{}", path.display());
            0
        }
        None => {
            eprintln!(
                "unknown path target '{target}' (want: daily, daily-dir, refs, refs-today, root, backlog, scheduled, recurring, zettel, meetings, archive, index, projects, captures, captures-today, inbox)"
            );
            2
        }
    }
}

/// `notes focus [--all] [verb]`.
fn cmd_focus(prof: &Prof, log: &Log, all: bool, sub: Option<FocusCmd>) -> Result<i32> {
    // `--all` is a read-only cross-profile dump; pairing it with a write verb is
    // always a mistake. Reject it rather than silently discarding the write.
    // (Clap's `conflicts_with` takes an arg id and cannot reference a subcommand,
    // so the check lives here.)
    if all && !matches!(sub, None | Some(FocusCmd::List)) {
        bail!("`--all` is read-only and cannot be combined with a write subcommand");
    }
    if all {
        return focus::list_all(log);
    }
    match sub {
        None | Some(FocusCmd::List) => focus::list(prof, log),
        Some(FocusCmd::Add { text }) => focus::add(prof, log, &text.join(" ")),
        Some(FocusCmd::Done { query }) => focus::done(prof, log, &query.join(" ")),
        Some(FocusCmd::Rm { query }) => focus::rm(prof, log, &query.join(" ")),
        Some(FocusCmd::Ingest { query, exact }) => {
            focus::ingest(prof, log, &focus::pick(prof, &query.join(" "), exact)?)
        }
        Some(FocusCmd::Mv {
            query,
            exact,
            to,
            tag,
            untag,
        }) => focus_move::mv(
            prof,
            log,
            &focus::pick(prof, &query.join(" "), exact)?,
            to.as_deref(),
            tag.as_deref(),
            untag,
        ),
        Some(FocusCmd::Start { query, exact }) => {
            focus_sweep::start(prof, log, &focus::pick(prof, &query.join(" "), exact)?)
        }
        Some(FocusCmd::Sweep) => focus_sweep::sweep(prof, log),
    }
}

/// Every verb that writes holds the ptask lock across its read-modify-write and id minting, so
/// two writers never lose a row or mint one id twice.
fn write_lock(prof: &Prof, sub: &Option<PtaskCmd>) -> Result<Option<crate::md::FileLock>> {
    Ok(match sub {
        None
        | Some(
            PtaskCmd::List { .. }
            | PtaskCmd::Epics
            | PtaskCmd::Show { .. }
            | PtaskCmd::Dropped { .. }
            | PtaskCmd::Inbox {
                sub: None | Some(PtaskInboxCmd::Show { .. } | PtaskInboxCmd::Dropped { .. }),
                ..
            }
            | PtaskCmd::Similar { .. }
            | PtaskCmd::Propose { .. }
            | PtaskCmd::Redate { dry_run: true, .. }
            | PtaskCmd::Retire(project_tasks::RetireArgs { dry_run: true, .. }),
        ) => None,
        Some(_) => Some(prof.lock(project_tasks::LOCK)?),
    })
}

/// `notes ptask <name> [--owner <who>] [verb]`: the sheet's verbs, writers under the ptask lock.
fn cmd_ptask(
    prof: &Prof,
    log: &Log,
    name: &str,
    owner: Option<Lane>,
    exact: bool,
    sub: Option<PtaskCmd>,
) -> Result<i32> {
    let name = project_map::canonical(name);
    let lane = owner.unwrap_or(Lane::Human);
    let sheet = project_tasks::sheet_of(prof, &name)?;
    let pick = |query: &[String]| -> anyhow::Result<Pick> {
        let pick = Pick::new(&query.join(" "), exact)?;
        match &sheet {
            Some(sheet) => pick.resolve_owned(sheet, lane),
            None => Ok(pick),
        }
    };
    // A choice is an ask: posted before the lock, which the ask's own `notes ptask add` may take.
    if let Some(rc) = crate::ptask_decision(log, &name, lane, owner, &sub)? {
        return Ok(rc);
    }
    let _lock = write_lock(prof, &sub)?;
    let writer = project_tasks::Writer::from_env(None);
    let Some(sub) = sub else {
        return project_tasks::list(prof, &name, None, false, lane);
    };
    let ctx = PtaskCtx {
        prof,
        log,
        name: &name,
        lane,
        owner,
        exact,
        pick: &pick,
        writer: &writer,
    };
    match sub {
        PtaskCmd::File { .. } => cmd_ptask_file(&ctx, sub),
        PtaskCmd::Edit { .. } => cmd_ptask_edit(&ctx, sub),
        PtaskCmd::Owner { id, who, details } => {
            project_tasks::set_owner(prof, log, &name, &id, who, &details)
        }
        // Vouched as `ptask add --origin` is: the runner's own name, or its script's.
        PtaskCmd::Retire(a) => {
            let by = project_tasks::Writer::from_env(Some(&a.origin));
            project_tasks::retire(prof, log, &name, lane, &a, &by)
        }
        PtaskCmd::Release { id } => project_tasks::release(prof, log, &name, &id, lane),
        PtaskCmd::Wait { unstart, id } => project_tasks::wait(prof, log, &name, &id, unstart, lane),
        PtaskCmd::Show { id } => project_tasks::show(prof, &name, &id),
        PtaskCmd::Dropped { all, json } => project_tasks::dropped(prof, &name, all, json),
        _ => cmd_ptask_verb(&ctx, sub),
    }
}

/// The ptask verbs that take a row query and run one `project_tasks` call.
fn cmd_ptask_verb(ctx: &PtaskCtx, sub: PtaskCmd) -> Result<i32> {
    let PtaskCtx {
        prof,
        log,
        name,
        lane,
        pick,
        writer,
        ..
    } = *ctx;
    match sub {
        PtaskCmd::List { version, all } => {
            project_tasks::list(prof, name, version.as_deref(), all, lane)
        }
        PtaskCmd::Epics => project_tasks::list_epics(prof, name, lane),
        add @ PtaskCmd::Add { .. } => ptask_add(prof, log, name, lane, ctx.owner, add),
        PtaskCmd::Move {
            to,
            project,
            children,
            query,
        } => ptask_move(
            prof,
            log,
            name,
            &pick(&query)?,
            to,
            project,
            lane,
            writer,
            children.as_ref(),
        ),
        cmd @ (PtaskCmd::Done { .. } | PtaskCmd::Drop { .. }) => {
            ptask_close(prof, log, name, pick, cmd, lane)
        }
        PtaskCmd::Redate { on, dry_run, id } => {
            project_tasks::redate(prof, log, name, &id, &on, dry_run)
        }
        PtaskCmd::Reopen { why, id } => project_tasks::reopen(prof, log, name, &id, &why, lane),
        PtaskCmd::Unfile { why, query } => {
            project_tasks::unfile(prof, log, name, &pick(&query)?, &why, lane)
        }
        PtaskCmd::Start { query } => project_tasks::start(prof, log, name, &pick(&query)?, lane),
        PtaskCmd::Run { query } => project_tasks::run(prof, log, name, &pick(&query)?, lane),
        PtaskCmd::Unstart { query } => {
            project_tasks::unstart(prof, log, name, &pick(&query)?, lane)
        }
        PtaskCmd::Inbox { json, sub } => cmd_ptask_inbox(ctx, json, sub),
        PtaskCmd::Split(a) => project_tasks::split(prof, log, name, &a, lane),
        PtaskCmd::Propose { text } => {
            println!("{}", propose::proposed_row(&text.join(" "), name));
            Ok(0)
        }
        PtaskCmd::Similar(a) => project_tasks::similar_rows(prof, name, &a),
        PtaskCmd::Tag(t) => ptask_tag(prof, log, name, &pick(&t.query)?, t, lane, writer),
        PtaskCmd::Promote { query } => {
            project_tasks::step(prof, log, name, &pick(&query)?, -1, lane, writer)
        }
        PtaskCmd::Demote { query } => {
            project_tasks::step(prof, log, name, &pick(&query)?, 1, lane, writer)
        }
        PtaskCmd::Sweep { dry_run } => project_tasks::sweep(prof, log, name, dry_run, lane),
        // File, Edit, Owner, Retire, Release, Wait, Show and Dropped: their own route in `cmd_ptask`.
        _ => unreachable!("routed by cmd_ptask"),
    }
}

/// `notes ptask <name> file`: move a row to its filing (project, lane, version or a duplicate).
fn cmd_ptask_file(ctx: &PtaskCtx, sub: PtaskCmd) -> Result<i32> {
    let PtaskCmd::File {
        rows,
        dup,
        project,
        to,
        detail,
        want,
        why,
        query,
    } = sub
    else {
        unreachable!("routed by cmd_ptask")
    };
    let how = project_tasks::Filing {
        project,
        // `--owner` is the lane the line is filed to; the line itself is read off the human
        // sheet's `## Inbox`, the one inbox a project has.
        lane: ctx.lane,
        want: want.as_deref().map(projects::want_channel).transpose()?,
        why,
        how: match dup {
            Some(id) => project_tasks::How::Dup(id),
            None => project_tasks::How::Rows {
                texts: rows,
                to,
                details: detail,
            },
        },
    };
    project_tasks::file(ctx.prof, ctx.log, ctx.name, &inbox_pick(ctx, &query)?, &how)
}

/// The inbox line a query names: its words, or with `--exact` its whole line or whole words. An
/// inbox line is no row yet, so it is never resolved against the board's rows.
fn inbox_pick(ctx: &PtaskCtx, query: &[String]) -> Result<Pick> {
    Pick::line(&query.join(" "), ctx.exact)
}

/// `notes ptask <name> inbox [verb]`: list the Inbox, or act on one of its lines.
fn cmd_ptask_inbox(ctx: &PtaskCtx, json: bool, sub: Option<PtaskInboxCmd>) -> Result<i32> {
    let (prof, log, name) = (ctx.prof, ctx.log, ctx.name);
    match sub {
        None => project_tasks::inbox(prof, name, json),
        Some(PtaskInboxCmd::Add { detail, words }) => {
            project_tasks::inbox_add(prof, log, name, &words.join(" "), &detail)
        }
        Some(PtaskInboxCmd::Show { query }) => {
            project_tasks::inbox_show(prof, name, &inbox_pick(ctx, &query)?)
        }
        Some(PtaskInboxCmd::Edit { to, query }) => {
            project_tasks::inbox_edit(prof, log, name, &inbox_pick(ctx, &query)?, &to)
        }
        Some(PtaskInboxCmd::Drop { why, query }) => {
            project_tasks::inbox_drop(prof, log, name, &inbox_pick(ctx, &query)?, &why)
        }
        Some(PtaskInboxCmd::Restore { query }) => {
            project_tasks::inbox_restore(prof, log, name, &inbox_pick(ctx, &query)?)
        }
        Some(PtaskInboxCmd::Dropped { json }) => project_tasks::inbox_dropped(prof, name, json),
    }
}

/// `notes ptask <name> edit`: rewrite a row's text, or its brief.
fn cmd_ptask_edit(ctx: &PtaskCtx, sub: PtaskCmd) -> Result<i32> {
    let PtaskCmd::Edit {
        text,
        append,
        detail,
        brief,
        allow_unbriefed,
        was,
        link,
        cause,
        origin,
        query,
    } = sub
    else {
        unreachable!("routed by cmd_ptask")
    };
    if let (Some(id), Some(origin)) = (cause, origin) {
        let by = project_tasks::Writer::from_env(Some(&origin));
        let pick = (ctx.pick)(&query)?;
        return project_tasks::stamp_cause(
            ctx.prof, ctx.log, ctx.name, &pick, ctx.lane, &id, &origin, by,
        );
    }
    match brief {
        Some(b) => project_tasks::rebrief(
            ctx.prof,
            ctx.log,
            ctx.name,
            &(ctx.pick)(&query)?,
            &b,
            allow_unbriefed,
            ctx.lane,
        ),
        None => project_tasks::retext(
            ctx.prof,
            ctx.log,
            ctx.name,
            &(ctx.pick)(&query)?,
            text.as_deref(),
            append.as_deref(),
            &detail,
            was,
            link.then_some(standing::SYSTEMS_BIN),
            ctx.lane,
            ctx.writer,
        ),
    }
}

/// `notes board`: the board page, or one of its printed views.
/// `notes log`: the steps replay, one row's git history, one line's trace, or the filtered record.
fn cmd_log(prof: &Prof, cmd: Cmd) -> Result<i32> {
    match cmd {
        cmd @ Cmd::Log { steps: true, .. } => steps::run(prof, cmd),
        Cmd::Log {
            history: Some(id),
            json,
            ..
        } => crate::history::run(prof, &id, json),
        Cmd::Log {
            trace: Some(words),
            json,
            ..
        } => ingest::trace(prof, &words, json),
        Cmd::Log {
            day,
            days,
            project,
            id,
            action,
            by,
            item,
            json,
            ..
        } => {
            let filter = ingest::Filter::new(project, id, action, by, item);
            ingest::log(prof, day.as_deref(), days, &filter, json)
        }
        _ => unreachable!("cmd_log takes Cmd::Log"),
    }
}

fn cmd_board(log: &Log, cmd: Cmd) -> Result<i32> {
    let Cmd::Board {
        json,
        done_days,
        version,
        projects,
        ids,
        later,
        waiting,
        epics,
        weigh: _,
    } = cmd
    else {
        unreachable!("cmd_board takes Cmd::Board only")
    };
    if let Some(v) = version {
        board::print_version(&v, &projects, json)
    } else if !ids.is_empty() {
        board::print_ids(&ids)
    } else if epics {
        board::print_epics()
    } else if json {
        board::print_json(done_days, later, waiting)
    } else {
        board::run(log)
    }
}

/// `notes outbox [verb]`.
fn cmd_outbox(prof: &Prof, log: &Log, sub: Option<OutboxCmd>) -> Result<i32> {
    match sub {
        None => outbox::list(prof, false),
        Some(OutboxCmd::List { json }) => outbox::list(prof, json),
        Some(OutboxCmd::Split) => outbox::split(prof),
        Some(OutboxCmd::Show { exact, query, .. }) if !query.is_empty() => {
            outbox::show_line(prof, &Pick::line(&query.join(" "), exact)?)
        }
        Some(OutboxCmd::Show { json, .. }) => outbox::show(prof, json),
        Some(OutboxCmd::Edit(e)) => outbox::edit_line(prof, log, &e.line.pick()?, &e.to),
        Some(OutboxCmd::Put { base }) => outbox::put(prof, log, &base, &read_stdin()?),
        Some(OutboxCmd::Add { text }) => outbox::add(prof, log, &text.join(" ")),
        Some(OutboxCmd::Move { project, why, raw }) => {
            outbox::move_line(prof, log, &project, why.as_deref(), &raw.join(" "))
        }
        Some(OutboxCmd::Answer { raw }) => {
            outbox::answer(prof, log, &raw.join(" "), &read_stdin()?)
        }
        Some(OutboxCmd::Drop(d)) => outbox::drop_line(prof, log, &d.line.pick()?, &d.why),
        Some(OutboxCmd::Restore(line)) => outbox::restore_line(prof, log, &line.pick()?),
        Some(OutboxCmd::Dropped { json }) => outbox::dropped(prof, json),
        Some(OutboxCmd::Idea { project, raw }) => {
            outbox::idea_line(prof, log, &project, &raw.join(" "))
        }
        Some(OutboxCmd::File { dry_run }) => outbox::file_waiting(prof, log, dry_run),
        Some(OutboxCmd::Tags { json }) => outbox::tags(json),
    }
}

/// `notes inbox [verb]`.
fn cmd_inbox(prof: &Prof, log: &Log, sub: Option<InboxCmd>) -> Result<i32> {
    match sub {
        None | Some(InboxCmd::List) => inbox::list(prof, log)?,
        Some(InboxCmd::Add { text }) => inbox::add(prof, log, &text.join(" "))?,
        Some(InboxCmd::Archive {
            target,
            stale,
            before,
        }) => inbox::archive(prof, log, target.as_deref(), stale, before.as_deref())?,
        Some(InboxCmd::Show(line)) => return inbox::show_line(prof, &line.pick()?),
        Some(InboxCmd::Edit(e)) => return inbox::edit_line(prof, log, &e.line.pick()?, &e.to),
        Some(InboxCmd::Drop(d)) => return inbox::drop_line(prof, log, &d.line.pick()?, &d.why),
        Some(InboxCmd::Restore(line)) => return inbox::restore_line(prof, log, &line.pick()?),
        Some(InboxCmd::Dropped { json }) => return inbox::dropped(prof, json),
    }
    Ok(0)
}

/// `notes comms [verb]`.
fn cmd_comms(prof: &Prof, log: &Log, sub: Option<CommsCmd>) -> Result<i32> {
    match sub {
        None | Some(CommsCmd::List) => comms::list(prof, log)?,
        Some(CommsCmd::Refresh) => comms::refresh_cmd(prof, log)?,
        Some(CommsCmd::Status) => comms::status(log)?,
        Some(CommsCmd::Stats { fresh }) => comms::stats(fresh, log)?,
    }
    Ok(0)
}

/// `notes config`: the resolved profile, this machine's own, or every profile name.
fn cmd_config(prof: &Prof, profiles: bool, machine_profile: bool) -> Result<i32> {
    if machine_profile {
        println!("{}", config::machine_profile()?);
    } else if profiles {
        for name in config::all_profile_names()? {
            println!("{name}");
        }
    } else {
        config::print(prof);
        if let Ok(c) = config::comms_config() {
            if !c.accounts.is_empty() {
                config::print_comms(&c);
            }
        }
    }
    Ok(0)
}

/// `notes projects`: a whole-vault or value-taking flag first, then the read views, then the
/// lifecycle flags.
fn cmd_projects(prof: &Prof, log: &Log, a: ProjectsArgs) -> Result<i32> {
    if let Some(code) = cmd_projects_flag(prof, log, &a)? {
        return Ok(code);
    }
    if a.json && !a.stats && a.roadmap.is_none() && a.sprints.is_none() {
        project_space::print_or_bail(prof, a.name.as_deref())?;
        return Ok(0);
    }
    if projects::print_view(
        prof,
        a.stats,
        a.sprints.as_deref(),
        a.version.as_deref(),
        a.name.as_deref(),
        a.json,
    )? {
        return Ok(0);
    }
    cmd_projects_lifecycle(prof, log, a)?;
    Ok(0)
}

/// Runs `lab_refresh::kick` when `changed`: the lab's summary pages follow a project write.
fn kick_if(changed: bool) {
    if changed {
        lab_refresh::kick();
    }
}

/// The `projects` flags that stand alone (`--sweep`, `--stage`, `--prio` and the like): the exit
/// code when one ran, None when none was given.
fn cmd_projects_flag(prof: &Prof, log: &Log, a: &ProjectsArgs) -> Result<Option<i32>> {
    let set = a.set.as_deref();
    if let Some(n) = &a.backfill {
        kick_if(backfill::backfill(prof, log, n, &a.repo, a.dry_run)?);
        return Ok(Some(0));
    }
    if a.sweep {
        // Exits 1 when a sheet failed, so the nightly runner reads the failure.
        let rc = project_tasks::sweep_all(log, a.dry_run)?;
        kick_if(!a.dry_run);
        return Ok(Some(rc));
    }
    // Handled before the lifecycle match because these take a VALUE (`--set`), which its
    // name-keyed tuple has no room for.
    if projects::ladder_read(a.stages, a.front_page.as_deref())? || cmd_projects_read(prof, a)? {
        return Ok(Some(0));
    }
    if let Some(n) = &a.stage {
        projects::stage(prof, log, n, set)?;
        kick_if(set.is_some());
        return Ok(Some(0));
    }
    if let Some(n) = &a.group {
        projects::group(prof, log, n, set)?;
        kick_if(set.is_some());
        return Ok(Some(0));
    }
    if let Some(n) = &a.prio {
        projects::prio(prof, log, n, set, a.hours)?;
        kick_if(set.is_some());
        return Ok(Some(0));
    }
    if let Some(n) = &a.intake {
        projects::intake(prof, log, n, set)?;
        kick_if(set.is_some());
        return Ok(Some(0));
    }
    if let Some(n) = &a.inbox {
        projects::inbox(prof, log, n, set)?;
        kick_if(set.is_some());
        return Ok(Some(0));
    }
    if let Some(n) = &a.dispatch {
        projects::dispatch(prof, log, n, set)?;
        kick_if(set.is_some());
        return Ok(Some(0));
    }
    if let Some(n) = &a.target {
        projects::target(prof, log, n, set)?;
        kick_if(set.is_some());
        return Ok(Some(0));
    }
    if let Some(n) = &a.commit {
        let w = project_tasks::Writer::from_env(None);
        projects::commit_window(prof, log, n, a.hours, a.queue.as_deref(), &w)?;
        return Ok(Some(0));
    }
    // Two values (name + destination), so it sits beside --stage, not in the lifecycle tuple.
    if let (Some(n), Some(dest)) = (&a.move_project, &a.to_profile) {
        projects::move_to_profile(prof, log, n, dest)?;
        lab_refresh::kick();
        return Ok(Some(0));
    }
    Ok(None)
}

/// The `projects` reads that take no `--set` and print one answer (`--prios`, `--switches`,
/// `--status-date <name>`): true when one ran.
fn cmd_projects_read(prof: &Prof, a: &ProjectsArgs) -> Result<bool> {
    if a.prios {
        projects::prios()?;
    } else if a.switches {
        projects::switches()?;
    } else if let Some(n) = &a.status_date {
        projects::status_date(prof, n)?;
    } else {
        return Ok(false);
    }
    Ok(true)
}

/// The `projects` lifecycle and read flags: they take precedence over the plain list.
fn cmd_projects_lifecycle(prof: &Prof, log: &Log, a: ProjectsArgs) -> Result<()> {
    let level = if a.major {
        Some(projects::Bump::Major)
    } else if a.minor {
        Some(projects::Bump::Minor)
    } else if a.patch {
        Some(projects::Bump::Patch)
    } else {
        None
    };
    match (
        a.new,
        a.archive,
        a.restore,
        a.release,
        a.migrate,
        a.version_of,
        a.roadmap,
        a.agent_note,
        a.archived,
        a.name,
    ) {
        (Some(n), ..) => {
            projects::new_project(prof, log, &n, &projects::Overlays::load()?)?;
            lab_refresh::kick();
        }
        (_, Some(n), ..) => {
            projects::archive(prof, log, &n)?;
            lab_refresh::kick();
        }
        (_, _, Some(n), ..) => {
            projects::restore(prof, log, &n)?;
            lab_refresh::kick();
        }
        (_, _, _, Some(n), ..) => {
            let family = match (&a.checkout, &a.family) {
                (Some(c), Some(f)) => Some(shipped::Family::load(c, f, a.merges.as_deref())?),
                _ => None,
            };
            projects::release(
                prof,
                log,
                &n,
                level,
                a.force,
                a.carry,
                a.next.as_deref(),
                a.renumber,
                a.tag.as_deref(),
                family.as_ref(),
            )?;
            lab_refresh::kick();
        }
        (_, _, _, _, Some(n), ..) => {
            projects::migrate(prof, log, &n)?;
            lab_refresh::kick();
        }
        (_, _, _, _, _, Some(n), ..) => projects::show_version(prof, &n, a.cut)?,
        (_, _, _, _, _, _, Some(n), ..) => projects::show_roadmap(prof, &n, a.json)?,
        (_, _, _, _, _, _, _, Some(n), ..) => {
            projects::show_agent_note(prof, &n, a.version.as_deref())?
        }
        (_, _, _, _, _, _, _, _, true, _) => projects::list_archived(prof)?,
        (_, _, _, _, _, _, _, _, _, Some(n)) => projects::show(prof, &n)?,
        _ => projects::list(prof)?,
    }
    Ok(())
}
