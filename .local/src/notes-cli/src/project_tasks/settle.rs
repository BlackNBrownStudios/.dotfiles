//! epic proof, settling children, rewriting and re-briefing rows

use super::*;
use std::ops::ControlFlow;

/// Move the `#after/<id>` gate of every open row on the project's live sheets off `id`, a row that
/// just closed undelivered (a `--why` drop, a split): a dropped row never closes done, so the gate
/// would never clear and queue-starved would page on the waiter for good. The gate moves onto
/// `onto`, the rows now carrying `id`'s work (a split's children), or comes off when there are
/// none; each row is recorded as `tagged`. Prints one line per row moved on stderr, naming the
/// command that drops it should its work have gone with `id`. It runs once `id` is closed, so a
/// failure is printed with the command that frees each waiter by hand, never returned: the close
/// stands and the caller's own follow-up (a parent's close) still runs. A dup needs none:
/// `agent-queue gate` follows a dup-closed row to the row it was folded into. Why: naming the
/// waiters alone (ar-5747) left db-1019, db-1033 and mkt-51 starved on 2026-12-18 (ar-10531). A row
/// of `onto` itself only loses the gate ([`split_part`]).
pub(super) fn free_waiters(p: &Profile, log: &Logger, name: &str, id: &str, onto: &[String]) {
    match regate_waiters(p, log, name, id, onto) {
        Ok(lines) => lines.iter().for_each(|l| eprintln!("{l}")),
        Err(e) => eprintln!(
            "{id} is closed, but the rows gated #after/{id} on {name} could not be freed: {e}; \
             free each with notes ptask {name} tag --remove after/{id} <row>"
        ),
    }
}

fn regate_waiters(
    p: &Profile,
    log: &Logger,
    name: &str,
    id: &str,
    onto: &[String],
) -> Result<Vec<String>> {
    let gate = format!("after/{}", id.to_lowercase());
    let add: Vec<String> = onto.iter().map(|c| format!("#after/{c}")).collect();
    let change = std::iter::once(format!("-#{gate}"))
        .chain(add.iter().map(|t| format!("+{t}")))
        .collect::<Vec<_>>()
        .join(" ");
    let waits =
        |l: &str| md::row_id(l).as_deref() != Some(id) && md::find_hashtags(l).contains(&gate);
    let regate = |l: &str| {
        let off = md::find_hashtags_cased(l)
            .into_iter()
            .filter(|t| t.to_lowercase() == gate)
            .fold(l.to_string(), |l, t| md::drop_tag(&l, &format!("#{t}")));
        if split_part(l, onto) {
            return off;
        }
        add.iter().fold(off, |l, t| md::add_tag(&l, t))
    };
    let freed = rewrite_rows(p, log, name, "tagged", &change, waits, regate)?;
    Ok(freed
        .iter()
        .map(|l| {
            let wid = md::row_id(l).unwrap_or_else(|| md::task_text(l));
            let flag = crate::agent_sheet::owner(l).flag();
            let now = if split_part(l, onto) {
                "it came off: a part of a split waits on no other part".to_string()
            } else if onto.is_empty() {
                format!(
                    "it came off; if {wid}'s work went with {id}: notes ptask {name}{flag} drop --why \"went with {id}\" {wid}"
                )
            } else {
                format!("it now waits on {}", onto.join(", "))
            };
            format!("{wid} waited on {id} with #{gate}, which never clears now that {id} is dropped, so {now}")
        })
        .collect())
}

/// Whether `line` is one of `onto`, the rows a split put in its parent's place: its gate on the parent
/// comes off and none is added, since moving it onto `onto` would gate the row on itself, and split
/// siblings never wait on each other (fleet movedgates.rs `Copies::of`). Why: ar-12333 was split off
/// ar-11652 with `#after/ar-11652` in its text, got `#after/ar-12333`, and never started (ar-12444).
fn split_part(line: &str, onto: &[String]) -> bool {
    md::row_id(line).is_some_and(|w| onto.iter().any(|c| c.eq_ignore_ascii_case(&w)))
}

/// Close the children `hit` picks with `close` ([`rewrite_rows`]); a child closed `dropped:` frees
/// its waiters ([`free_waiters`]), as its parent does. A child closed `dup:` needs none: it is
/// followed by `agent-queue gate`, as its parent is.
fn close_children(
    p: &Profile,
    log: &Logger,
    name: &str,
    verb: &str,
    stamp: &str,
    hit: impl Fn(&str) -> bool,
    close: impl Fn(&str) -> String,
) -> Result<()> {
    let closed = rewrite_rows(p, log, name, verb, stamp, hit, close)?;
    if stamp.starts_with("dropped:") {
        for child in closed.iter().filter_map(|l| md::row_id(l)) {
            free_waiters(p, log, name, &child, &[]);
        }
    }
    Ok(())
}

/// Refuse an epic the agent would own: the human owns epics, and dispatch would start one as a
/// session. `add` and `file` both write rows, so both ask here.
pub(super) fn refuse_epic_on_board(lane: Lane, texts: &[&str]) -> Result<()> {
    if lane == Lane::Agent && texts.iter().any(|t| crate::epics::is_epic(t)) {
        bail!("an epic belongs to the human: file it with no `--owner agent`, not as an agent row");
    }
    Ok(())
}

/// Refuse to close an epic on a PR alone: all its leaves landing is the state before verified,
/// and closing there would turn merged back into done. Checked before the edit, so a refusal
/// writes nothing. `--unverified` stays open to it: that stamp says so out loud, and the
/// epic then reads closed but not verified.
pub(super) fn refuse_landed_as_proof(
    p: &Profile,
    name: &str,
    pick: &Pick,
    stamp: &str,
) -> Result<()> {
    let Some((_, content)) = sheet_and_content(p, name)? else {
        return Ok(());
    };
    match find_open(&content, pick) {
        Some(row) => check_epic_proof(&row, stamp),
        None => Ok(()),
    }
}

/// The gate itself, kept out of [`refuse_landed_as_proof`] so it is testable without a vault.
pub(super) fn check_epic_proof(row: &str, stamp: &str) -> Result<()> {
    if crate::epics::is_epic(row) && !crate::epics::proves_outcome(stamp) {
        // One line: agent-land reports only a failure's last line.
        bail!(
            "an epic closes on proof of its outcome, and a PR only proves it landed: pass \
             --proof with what was seen live (a URL, a run, a screenshot, the human's word)"
        );
    }
    Ok(())
}

/// What `--children` does with the open children of a row that closes.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Children {
    /// `--children drop`: close every open row under it, at any depth, with its own stamp.
    Close,
    /// `--children <id>`: move each open child under that row.
    Onto(String),
}

impl Children {
    pub(crate) fn parse(raw: &str) -> Result<Children> {
        let r = raw.trim().to_lowercase();
        if r == "drop" {
            return Ok(Children::Close);
        }
        if md::is_row_id(&r) {
            return Ok(Children::Onto(r));
        }
        bail!(
            "--children takes drop (close them with this row) or the id of the row to move them under (like ar-142), not '{raw}'"
        )
    }
}

/// How a closing row closes a child: its verb, its stamp, the rewrite, and a check each child
/// must pass first.
pub(super) type Closer<'a> = (
    &'a str,
    &'a str,
    &'a dyn Fn(&str) -> String,
    &'a dyn Fn(&str) -> Result<()>,
);

/// Settle the open children (`#of/<its id>`) of the row `pick` names before it closes: a parent
/// weighs what its children weigh, so closing it over them would report open work as done.
/// `how` says what happens to them: [`Children::Close`] closes every open row under it with
/// `closer`, [`Children::Onto`] moves each open child under that row. With no `how`, open
/// children are refused, naming both. An open child in another project ([`open_elsewhere`]) of a
/// row that closes is refused whatever `how` says; `row_closes` is false for a move, whose row
/// stays open under its id, so only the rows `--children drop` closes count. Every refusal comes
/// before any write.
#[allow(clippy::too_many_arguments)]
pub(super) fn settle_children(
    p: &Profile,
    log: &Logger,
    name: &str,
    pick: &Pick,
    how: Option<&Children>,
    closer: Closer,
    row_closes: bool,
) -> Result<()> {
    let Some((row, id)) = sheet_and_content(p, name)?
        .and_then(|(_, content)| find_open(&content, pick))
        .and_then(|row| md::row_id(&row).map(|id| (row, id)))
    else {
        return Ok(());
    };
    let dir = projects::project_dir(p, name)?;
    let ix = crate::epics::Index::of(&dir, projects::open_version(&dir));
    let open = ix.open_under(&id);
    refuse_elsewhere(p, name, &ix, &id, &open, how, row_closes)?;
    if open.is_empty() {
        return Ok(());
    }
    let (verb, stamp, close, check) = closer;
    let child_of = |l: &str, ids: &HashSet<String>| {
        !crate::epics::is_epic_check(l)
            && crate::epics::parent_of(l).is_some_and(|p| ids.contains(&p))
    };
    // The row's own close passes edit's refusals before any child is written.
    if how.is_some() {
        refuse_row_edit(&row, &written(&row, close(&row)))?;
    }
    match how {
        None => {
            // One line: agent-land reports only a failure's last line. agent-queue
            // `agent-queue store row-parent-unstart` (fleet src/queue/rowparent.rs) matches " open child row(s) (".
            bail!(
                "{id} has {} open child row(s) ({}); pass --children drop to close them with it, \
                 or --children <id> to move them under another row",
                open.len(),
                open.join(", ")
            );
        }
        Some(Children::Onto(to)) => {
            if *to == id {
                bail!("{id} cannot take its own children: name another row for them");
            }
            if let Some(chain) = ix.chain(&id, to) {
                bail!(
                    "{to} is under {id} ({}), so moving {id}'s children onto it would make a loop; \
                     pass --children drop, or --children <id> naming a row outside {id}",
                    chain.join(" -> ")
                );
            }
            let open_ids = live_rows(p, name)?;
            if !open_ids
                .iter()
                .any(|l| md::row_id(l).as_deref() == Some(to.as_str()))
            {
                bail!(
                    "{to} is no open row of {name}, so {id}'s {} open child row(s) have nowhere \
                     to go; pass --children drop, or --children <id> naming an open row",
                    open.len()
                );
            }
            let ids = HashSet::from([id.clone()]);
            let (from, onto) = (format!("#of/{id}"), format!("#of/{to}"));
            let why = format!("-{from} +{onto}");
            let moved = |l: &str| md::add_tag(&md::drop_tag(l, &from), &onto);
            for row in open_ids.iter().filter(|l| child_of(l, &ids)) {
                refuse_row_edit(row, &moved(row))?;
            }
            rewrite_rows(p, log, name, "tagged", &why, |l| child_of(l, &ids), moved)?;
        }
        Some(Children::Close) => {
            let mut ids: HashSet<String> = ix.descendants(&id).into_iter().collect();
            ids.insert(id.clone());
            for row in live_rows(p, name)?.iter().filter(|l| child_of(l, &ids)) {
                if let Some(why) = started_refusal(row, &id) {
                    bail!("{why}");
                }
                check(row)?;
                refuse_row_edit(row, &written(row, close(row)))?;
            }
            close_children(p, log, name, verb, stamp, |l| child_of(l, &ids), close)?;
        }
    }
    Ok(())
}

/// Refuse to close `id` (open children here: `open`) while a row in another project is open under
/// it, or under a row `--children drop` closes with it: `how` writes only this project's sheets.
/// A move (`row_closes` false) keeps `id` open, so only the rows it drops count.
fn refuse_elsewhere(
    p: &Profile,
    name: &str,
    ix: &crate::epics::Index,
    id: &str,
    open: &[String],
    how: Option<&Children>,
    row_closes: bool,
) -> Result<()> {
    let mut closing = HashSet::new();
    if row_closes {
        closing.insert(id.to_string());
    }
    if how == Some(&Children::Close) {
        closing.extend(ix.descendants(id));
    }
    if closing.is_empty() {
        return Ok(());
    }
    let elsewhere = open_elsewhere(p, name, &closing)?;
    if elsewhere.is_empty() {
        return Ok(());
    }
    // Keeps the " open child row(s) (" phrase `agent-queue store row-parent-unstart` matches.
    let all: Vec<String> = open.iter().chain(&elsewhere).cloned().collect();
    bail!(
        "{id} has {} open child row(s) ({}), {} of them in another project, where --children does \
         not reach: move each under another row there (notes ptask <project> tag <child> \
         --remove of/<parent> --add of/<row>) or close it, then run this again",
        all.len(),
        all.join(", "),
        elsewhere.len()
    );
}

/// Why `--children drop` under `parent` leaves `row` open: a started row (`[/]`) is closed by
/// whoever started it, its queue item (queued, or running with `run:`) or a person's `start`.
fn started_refusal(row: &str, parent: &str) -> Option<String> {
    let who = if is_running(row) {
        "is running as a queue item, so its session closes it"
    } else {
        "is started (its queue item is queued, or a person started it), so its starter closes it"
    };
    md::is_in_progress(row).then(|| {
        format!(
            "{} under {parent} {who}; pass --children <id> to move the open children instead",
            md::row_id(row).unwrap_or_else(|| md::task_text(row))
        )
    })
}

/// Close each open parent, from `parent` up, whose last open child just closed: a parent whose
/// children carry its work is done when they are, so it is never the reason a finished or
/// unneeded row stays open. Done (`children: <ids>`) when any child was done, dropped when every
/// one was. A parent may sit in another project than `name` ([`crate::epics::holder`]), and its
/// children in any project ([`rows_elsewhere`]): each is judged in the tree of the project holding
/// it, with the other projects' rows under it added, so the climb crosses projects (ar-10233). An
/// epic never closes this way ([`crate::epics::Index::spent`]), nor does a row a live queue item
/// holds, queued or running (its session closes it), nor one with an open child anywhere, nor
/// `dup` when the climb reaches it, the row a drop folded its work into. Why: `drop ar-9487 --dup
/// ar-9066` closed its parent ar-9066 while an item was queued on it (ar-9515).
pub(super) fn close_spent_parents(
    p: &Profile,
    log: &Logger,
    name: &str,
    mut parent: Option<String>,
    day: chrono::NaiveDate,
    dup: Option<&str>,
) -> Result<()> {
    let mut name = name.to_string();
    let mut dir = projects::project_dir(p, &name)?;
    let mut seen = HashSet::new();
    while let Some(id) = parent.take() {
        if !seen.insert(id.clone()) || dup == Some(id.as_str()) {
            break;
        }
        let Some((n, d, ix)) = tree_holding(p, &name, &dir, &id) else {
            break;
        };
        (name, dir) = (n, d);
        let Some(spent) = ix.spent(&id) else {
            break;
        };
        if held(&id, &queue_bin()).unwrap_or_else(|e| {
            eprintln!("{id} stays open: could not ask the queue whether a live item works it: {e}");
            true
        }) {
            break;
        }
        let hit = |l: &str| md::row_id(l).as_deref() == Some(id.as_str()) && !is_running(l);
        let rows = if spent.done == 0 {
            let stamp = "dropped: every child was dropped or moved";
            let rows = rewrite_rows(p, log, &name, "dropped", stamp, hit, |l| {
                md::add_marker(&closed(l), stamp)
            })?;
            if !rows.is_empty() {
                free_waiters(p, log, &name, &id, &[]);
            }
            rows
        } else {
            // The proof is on the children; one closed unverified leaves the parent unverified too.
            let ids = Some(spent.ids.join(" ")).filter(|i| !i.is_empty());
            let ids = ids.unwrap_or_else(|| "closed".to_string());
            let stamp = if spent.unverified {
                format!("unverified: its children closed, {ids}")
            } else {
                format!("children: {ids}")
            };
            let on = done_token(day);
            let hit = |l: &str| hit(l) && !held_for_release(l, &id, &name);
            rewrite_rows(p, log, &name, "done", &stamp, hit, |l| {
                md::add_marker(&md::add_marker(&closed(l), &on), &stamp)
            })?
        };
        parent = rows.first().and_then(|l| crate::epics::parent_of(l));
    }
    Ok(())
}

/// The project holding `id` from `name` on (`dir` first, then [`crate::epics::holder`]), with
/// its tree, the other projects' rows under `id` added; None when no project holds it, an open
/// child there already keeps it open (the other projects go unread), `name` resolves to another
/// profile's project of that name (a write by name would miss the row), or the other projects
/// cannot be read. Fails closed: a parent left open costs a hand close, one closed over an open
/// child reports open work as done.
fn tree_holding(
    p: &Profile,
    name: &str,
    dir: &Path,
    id: &str,
) -> Option<(String, PathBuf, crate::epics::Index)> {
    let want = [id.to_string()];
    let ix = crate::epics::Index::naming(dir, projects::open_version(dir), &want);
    let (name, dir, mut ix) = if ix.holds(id) {
        (name.to_string(), dir.to_path_buf(), ix)
    } else {
        crate::epics::holder(p, dir, id)?
    };
    if ix.has_open_child(id) {
        return None;
    }
    let canon = |d: &Path| fs::canonicalize(d).unwrap_or_else(|_| d.to_path_buf());
    if projects::project_dir(p, &name).map(|d| canon(&d)).ok() != Some(canon(&dir)) {
        eprintln!("{id} stays open: two profiles have a project named {name}, so a write by name could miss its row");
        return None;
    }
    match rows_elsewhere(p, &name, &HashSet::from(want)) {
        Ok(rows) => ix.adopt(rows),
        Err(e) => {
            eprintln!("{id} stays open: could not read the other projects for its children: {e}");
            return None;
        }
    }
    Some((name, dir, ix))
}

/// The open rows of other projects whose `#of/` names one of `ids`, each as `<id> at <project>
/// <owner> line N` (no parentheses: `agent-queue store row-parent-unstart` cuts the id list at the first
/// `)`). A row may sit under another project's row ([`crate::epics::Parents`]), which the project's
/// own tree ([`crate::epics::Index::open_under`]) never reads, so a close of its parent left it
/// open under a closed row.
pub(super) fn open_elsewhere(
    p: &Profile,
    name: &str,
    ids: &HashSet<String>,
) -> Result<Vec<String>> {
    Ok(rows_elsewhere(p, name, ids)?
        .into_iter()
        .filter(|(_, l)| md::is_open_task(l))
        .map(|(at, l)| {
            let who = md::row_id(&l).unwrap_or_else(|| md::task_text(&l));
            format!("{who} at {at}")
        })
        .collect())
}

/// The rows, open or closed, of other projects whose `#of/` names one of `ids`, an epic's verify
/// row left out, each as (`<project> <owner or note> line N`, line). Read from the `## Tasks` of
/// each live sheet and from every `versions/` note, where a row goes once it closes (the files
/// [`crate::epics::Index`] reads for its own project), of `p`'s projects, then every profile's (a
/// row id is unique across them); a test reads only `p`'s.
pub(super) fn rows_elsewhere(
    p: &Profile,
    name: &str,
    ids: &HashSet<String>,
) -> Result<Vec<(String, String)>> {
    let canon = |s: PathBuf| fs::canonicalize(&s).unwrap_or(s);
    let own = projects::project_dir(p, name)?;
    let mut seen: HashSet<PathBuf> = std::iter::once(own.clone())
        .chain(projects::version_child_dirs(&own))
        .map(canon)
        .collect();
    let mut dirs: Vec<(String, PathBuf)> = crate::daily::discover_project_dirs(p)
        .into_iter()
        .filter_map(|(n, s)| Some((n, s.parent()?.to_path_buf())))
        .collect();
    if cfg!(not(test)) {
        dirs.extend(crate::daily::all_project_dirs());
    }
    let named = |l: &str| {
        md::is_task(l)
            && !crate::epics::is_epic_check(l)
            && crate::epics::parent_of(l).is_some_and(|q| ids.contains(&q))
    };
    let mut out = Vec::new();
    for (proj, d) in dirs {
        if !seen.insert(canon(d.clone())) {
            continue;
        }
        for (path, at, live) in row_files(&proj, &d) {
            let Ok(content) = fs::read_to_string(&path) else {
                continue;
            };
            if !ids.iter().any(|id| content.contains(&format!("#of/{id}"))) {
                continue;
            }
            let rows: Vec<_> = if live {
                sheet::LIVE
                    .iter()
                    .flat_map(|h| md::section_numbered(&content, h))
                    .collect()
            } else {
                content
                    .lines()
                    .enumerate()
                    .map(|(i, l)| (i + 1, l))
                    .collect()
            };
            out.extend(rows.into_iter().filter(|(_, l)| named(l)).map(|(n, l)| {
                let at = if live {
                    format!("{at} {}", crate::agent_sheet::owner(l).name())
                } else {
                    at.clone()
                };
                (format!("{at} line {n}"), l.to_string())
            }));
        }
    }
    Ok(out)
}

/// The files a project's rows sit in, each as (path, `<project>` for its sheet or `<project>
/// <note>` for a `versions/` note, live): its one sheet, then every version note, its own and
/// its agent notes', where a row goes once it closes.
fn row_files(proj: &str, d: &Path) -> Vec<(PathBuf, String, bool)> {
    let sheet = task_sheet(d).map(|s| (s, proj.to_string(), true));
    let notes = [d.join("versions"), projects::agent_versions_dir(d)]
        .into_iter()
        .flat_map(|v| projects::version_notes(&v))
        .map(|(_, path)| {
            let at = format!(
                "{proj} {}",
                path.file_name().unwrap_or_default().to_string_lossy()
            );
            (path, at, false)
        });
    sheet.into_iter().chain(notes).collect()
}

/// The live sheets a project's tree is read from ([`crate::epics::Index::of`]): its own, then
/// those of the projects it versions, each as (sheet, project).
pub(super) fn live_sheets(p: &Profile, name: &str) -> Result<Vec<(PathBuf, String)>> {
    let dir = projects::project_dir(p, name)?;
    let mut dirs = vec![(dir.clone(), name.to_string())];
    dirs.extend(projects::version_child_dirs(&dir).into_iter().map(|c| {
        let n = c
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        (c, n)
    }));
    let mut out = Vec::new();
    for (d, n) in dirs {
        if let Some(sheet) = task_sheet(&d) {
            out.push((sheet, n));
        }
    }
    Ok(out)
}

/// Every open row on the project's live sheets ([`live_sheets`]).
pub(super) fn live_rows(p: &Profile, name: &str) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for (path, ..) in live_sheets(p, name)? {
        let content = fs::read_to_string(&path)?;
        out.extend(
            sheet::identity_rows(&content)
                .into_iter()
                .map(|(_, l)| l.to_string()),
        );
    }
    Ok(out)
}

/// How a row of the project at `dir` under `#of/<parent>` moves when `parent` is closed, in
/// this project or another ([`crate::epics::Parents`]): add, filing, tag and reopen each apply it
/// before they write, so none leaves an open row under a closed one (ar-6522: ar-7162 was added
/// under ar-7103 three hours after it closed).
pub(super) fn relink(p: &Profile, dir: &Path, parent: &str) -> Option<crate::epics::Relink> {
    crate::epics::Parents::of(p, dir, &[parent.to_string()]).relink(parent)
}

/// Rewrite with `f` every open row on the project's live sheets that `hit` names, each sheet
/// written once and each row recorded as `verb` with `why`. The rows as written, sheet order.
pub(super) fn rewrite_rows(
    p: &Profile,
    log: &Logger,
    name: &str,
    verb: &str,
    why: &str,
    hit: impl Fn(&str) -> bool,
    f: impl Fn(&str) -> String,
) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for (path, proj) in live_sheets(p, name)? {
        let content = fs::read_to_string(&path)?;
        let rows: Vec<usize> = sheet::identity_rows(&content)
            .into_iter()
            .filter(|(_, l)| hit(l))
            .map(|(n, _)| n - 1)
            .collect();
        if rows.is_empty() {
            continue;
        }
        let mut lines: Vec<String> = content.lines().map(str::to_string).collect();
        let mut changed = Vec::new();
        for i in rows {
            let new = f(&lines[i]);
            changed.push((std::mem::replace(&mut lines[i], new.clone()), new));
        }
        let mut joined = lines.join("\n");
        if content.ends_with('\n') {
            joined.push('\n');
        }
        let joined = changed.iter().fold(joined, |c, (_, new)| {
            sheet::settle_waiting(c, sheet::WAITING, new)
        });
        write_sheet(&path, &joined)?;
        log.info("ptask", &format!("{verb} in {} ({proj})", path.display()));
        for (old, new) in changed {
            let lane = crate::agent_sheet::owner(&old).name();
            let mut ev = crate::ingest::Event::row(verb, &proj, "", lane, &old);
            if verb == "done" {
                ev = ev.proof(why);
            }
            ev.why = Some(why.to_string());
            crate::ingest::record(p, &ev);
            println!("{verb} {}", new.trim());
            out.push(new);
        }
    }
    Ok(out)
}

/// The marker a `drop` stamps, its reason on one line, or the error saying it needs a reason.
pub(crate) fn drop_stamp(why: Option<&str>, dup: Option<&str>) -> Result<String> {
    let why = why.map(agent_core::lines::one_line);
    match (why, dup.map(str::trim)) {
        (Some(_), Some(_)) => bail!("--why and --dup are alternatives; pick one"),
        (Some(w), None) if !w.is_empty() => Ok(format!("dropped: {w}")),
        (None, Some(d)) if md::is_row_id(d) => Ok(format!("dup:{d}")),
        (None, Some(d)) => {
            bail!("--dup takes the id of the row this one duplicates (like ar-142), not '{d}'")
        }
        _ => bail!(
            "drop needs a reason. one of:\n  \
             --why \"<why>\"   stale, superseded, moved to its home (\"moved: ideas.md\")\n  \
             --dup <id>      the row it duplicates"
        ),
    }
}

/// A rewrite's `type(area): title #tags` with the title cut to [`projects::TITLE_MAX`] at a word,
/// and the whole title when it was cut, for a `full:` detail line. A title that fits comes back as
/// it is, so the words are never refused and never lost.
pub(super) fn fit_title(text: &str) -> (String, Option<String>) {
    let bare = text
        .split_whitespace()
        .filter(|w| !w.starts_with('#'))
        .collect::<Vec<_>>()
        .join(" ");
    let Some((ty, area, title)) = crate::md::row_prefix(&bare) else {
        return (text.to_string(), None);
    };
    if title.chars().count() <= projects::TITLE_MAX {
        return (text.to_string(), None);
    }
    let tags = text.split_whitespace().filter(|w| w.starts_with('#'));
    let head = format!("{ty}({area}): {}", crate::propose::cut(title));
    let fitted: Vec<&str> = std::iter::once(head.as_str()).chain(tags).collect();
    (fitted.join(" "), Some(title.to_string()))
}

/// `notes ptask <name> edit <query> --brief <text>` - replace the first matching open row's
/// brief ([`md::replace_brief`]): its detail lines become `brief`, its child rows stay. The row
/// owns its task's brief, so a correction lands here and a queue item re-snapshots it. A brief
/// that leaves an open agent row with no brief is refused and nothing is written
/// ([`left_unbriefed`]), as `split` refuses a row that is not ready, unless `allow_unbriefed`
/// (`--allow-unbriefed`): a writer copying text another record owns. One over what the dispatch
/// judge reads is written with a warning ([`warn_long`]), as every verb that writes a brief does.
pub fn rebrief(
    p: &Profile,
    log: &Logger,
    name: &str,
    pick: &Pick,
    brief: &str,
    allow_unbriefed: bool,
    lane: Lane,
) -> Result<i32> {
    let Some((sheet, content)) = sheet_and_content(p, name)? else {
        bail!("'{name}' has no task sheet yet");
    };
    let details = [brief.to_string()];
    let from = sheet::section_of(&content, |l| pick.hits(l));
    let Some(new) = md::replace_brief(&content, from, |l| pick.hits(l), &details) else {
        eprintln!("no open task matches '{pick}' in {name}");
        return Ok(1);
    };
    if let Some((row, why)) = left_unbriefed(&new, |l| pick.hits(l)).filter(|_| !allow_unbriefed) {
        bail!("the new brief leaves {row} unbriefed: {why}, so nothing was written");
    }
    write_sheet(&sheet, &new)?;
    log.info(
        "ptask",
        &format!("rebriefed in {} ({name})", sheet.display()),
    );
    warn_long(edited_agent_row(&new, |l| pick.hits(l)));
    let row = content.lines().find(|l| pick.hits(l));
    let mut ev = crate::ingest::Event::row(
        "detailed",
        name,
        "",
        lane.name(),
        row.unwrap_or(&pick.to_string()),
    );
    ev.why = Some("brief replaced".into());
    crate::ingest::record(p, &ev);
    println!("rebriefed '{pick}'");
    Ok(0)
}

/// `notes ptask <name> edit <query> --text|--append` - change the first matching task's
/// text in place: replace it, or add `append` to the end of it. Its place on the sheet, its
/// checkbox state and its tags stay as they were ([`md::retext_task`]); the one exception is
/// text-borne tags such as `#plan`, which `--text` drops when it leaves them out, while the
/// sizing (`#size/x`) is kept unless `--text` types its own, the reason (`#why/`)
/// unless `--text` types a reason or a priority, the owner (`#owner/`) unless `--text` types
/// one, and a gate tag (`#ask/<id>`, `#after/<row>`, `#hold/<res>`) is always kept
/// ([`carry_sizing`]).
/// A `#c` stamp or `#of/` link typed in `--text` is dropped when the row has one; a typed `#of/`
/// naming another parent is refused (re-parent with `ptask tag`), and so is a line break in
/// either ([`refuse_line_break`]).
///
/// Each of `details` becomes an indented line at the end of the row's block, after its
/// existing detail lines and child rows. `--detail` alone leaves the row's own line as it is.
///
/// `was` is the triager's rewrite of an open row, the backlog twin of [`file`]: the new text
/// must be `type(area): title`, the old words go first among `details` as `was: <words>`, a title
/// over 80 chars is cut at a word with the whole title on a `full:` line after it ([`fit_title`]), and
/// the old text's own tags (`#requested`, `#tier/3`, `#size/m`) carry over unless the new text
/// sets one of the same name ([`carry_tags`]).
///
/// `systems` (`--link`, the triager's backlog link pass) names the systems command, and the new
/// text then gets the standing-epic default link `add` gives a row ([`link_standing`]); a leaf
/// with no `#of/` that would stay unlinked is refused, exit 1, so a caller never counts it linked.
#[allow(clippy::too_many_arguments)]
pub fn retext(
    p: &Profile,
    log: &Logger,
    name: &str,
    pick: &Pick,
    text: Option<&str>,
    append: Option<&str>,
    details: &[String],
    was: bool,
    systems: Option<&str>,
    lane: Lane,
    writer: &Writer,
) -> Result<i32> {
    let (text, append) = edit_words(text, append)?;
    let rewrite;
    let (text, details): (Option<&str>, &[String]) = if was {
        match was_rewrite(p, name, pick, text, details)? {
            ControlFlow::Break(rc) => return Ok(rc),
            ControlFlow::Continue(r) => {
                rewrite = r;
                (Some(rewrite.0.as_str()), &rewrite.1[..])
            }
        }
    } else {
        (text, details)
    };
    let linked;
    let text = match link_text(p, log, name, pick, text, systems)? {
        ControlFlow::Break(rc) => return Ok(rc),
        ControlFlow::Continue(l) => {
            linked = l;
            linked.as_deref().or(text)
        }
    };
    let has_details = details.iter().any(|d| !d.trim().is_empty());
    let no_words = text.or(append).is_none_or(str::is_empty);
    if no_words && !has_details {
        bail!("edit needs the new words: --text \"<new text>\", --append \"<more>\" or --detail \"<line>\"");
    }
    if let Some(t) = text {
        refuse_text_change(p, name, pick, lane, t)?;
    }
    if has_details {
        if let Some(rc) = write_details(p, log, name, pick, lane, details, no_words)? {
            return Ok(rc);
        }
    }
    let new_row = |l: &str| {
        let new = match (text, append) {
            (Some(t), _) => carry_sizing(&md::task_text(l), t),
            (None, Some(a)) => format!("{} {a}", md::task_text(l)),
            (None, None) => unreachable!("checked above"),
        };
        Some(md::retext_task(l, &new))
    };
    refuse_rewrite(p, name, pick, writer, |l| new_row(l).unwrap_or_default())?;
    Ok(edit(p, log, name, pick, "edited", None, lane, new_row)?.0)
}

/// The words of `--text` and `--append` ([`row_words`]). Checked here as well as in
/// [`refuse_row_edit`], since the details and a `--link` epic are written before that guard runs.
fn edit_words<'a>(
    text: Option<&'a str>,
    append: Option<&'a str>,
) -> Result<(Option<&'a str>, Option<&'a str>)> {
    let words = |typed: Option<&'a str>| typed.map(row_words).transpose();
    Ok((words(text)?, words(append)?))
}

/// `--was`: the new text checked and fitted, with the row's old tags carried, and the detail
/// lines led by `was: <old words>` (and `full: <title>` when the title was cut). Breaks with
/// the exit code when no open row matches (1) or the words did not change (0).
fn was_rewrite(
    p: &Profile,
    name: &str,
    pick: &Pick,
    text: Option<&str>,
    details: &[String],
) -> Result<ControlFlow<i32, (String, Vec<String>)>> {
    let Some(t) = text.filter(|t| !t.is_empty()) else {
        bail!("--was rewrites a row, so it needs --text \"<type(area): title>\"");
    };
    if !projects::is_typed(t) {
        bail!("'{t}' is not `type(area): title` (notes-cli docs/board.md, \"The task row\"), so nothing was edited");
    }
    let (t, full) = fit_title(t);
    let t = t.as_str();
    let Some((_, content)) = sheet_and_content(p, name)? else {
        bail!("'{name}' has no task sheet yet");
    };
    let Some(line) = find_open(&content, pick) else {
        eprintln!("no open task matches '{pick}' in {name}");
        return Ok(ControlFlow::Break(1));
    };
    let old = md::task_text(&line);
    let words = |s: &str| -> Vec<String> {
        s.split_whitespace()
            .filter(|w| !w.starts_with('#'))
            .map(str::to_string)
            .collect()
    };
    if words(&old) == words(t) {
        eprintln!("unchanged: '{t}' has the row's own words, so nothing was edited");
        return Ok(ControlFlow::Break(0));
    }
    let mut with_was = vec![format!("was: {old}")];
    with_was.extend(full.map(|f| format!("full: {f}")));
    with_was.extend(details.iter().cloned());
    Ok(ControlFlow::Continue((carry_tags(&old, t), with_was)))
}

/// `--link`: the new text with the standing-epic default link `add` gives a row, or as typed
/// when the row already has its parent; None with no `--link` or no new text. Breaks with
/// exit 1 when no open row matches, or when the text wants a link and names no system of the
/// project.
fn link_text(
    p: &Profile,
    log: &Logger,
    name: &str,
    pick: &Pick,
    text: Option<&str>,
    systems: Option<&str>,
) -> Result<ControlFlow<i32, Option<String>>> {
    let (Some(t), Some(bin)) = (text.filter(|t| !t.is_empty()), systems) else {
        return Ok(ControlFlow::Continue(None));
    };
    // The row is found first: filing a standing epic for an edit that then matches
    // nothing would leave the epic behind with no row under it.
    let found = sheet_and_content(p, name)?.and_then(|(_, c)| find_open(&c, pick));
    let Some(row) = found else {
        eprintln!("no open task matches '{pick}' in {name}");
        return Ok(ControlFlow::Break(1));
    };
    // Refused here too, before the epic is filed, for the same reason.
    projects::refuse_retired(&row, t)?;
    crate::reasons::refuse_bad(&row, t)?;
    // A row that has its parent keeps it ([`md::retext_task`]), so a standing epic
    // filed for it would have no child.
    if md::split_parent(&row).1.is_some() {
        return Ok(ControlFlow::Continue(Some(t.to_string())));
    }
    let proj_dir = projects::project_dir(p, name)?;
    match link_standing(p, log, name, &proj_dir, &[t.to_string()], bin)? {
        Some(l) => Ok(ControlFlow::Continue(Some(l[0].clone()))),
        None if crate::standing::wants_link(t).is_some() => {
            eprintln!(
                "--link: '{t}' names no system of {name} (or {name} has no systems list), so nothing was edited"
            );
            Ok(ControlFlow::Break(1))
        }
        None => Ok(ControlFlow::Continue(Some(t.to_string()))),
    }
}

/// The new text may not move the row to another parent, and may not make a row an epic
/// (nor put an epic on the board).
fn refuse_text_change(p: &Profile, name: &str, pick: &Pick, lane: Lane, t: &str) -> Result<()> {
    let row = sheet_and_content(p, name)?.and_then(|(_, c)| find_open(&c, pick));
    refuse_reparent(row.as_deref(), name, t)?;
    if crate::epics::is_epic(t) {
        refuse_epic_on_board(lane, &[t])?;
        let was_epic = sheet_and_content(p, name)?
            .and_then(|(_, c)| find_open(&c, pick))
            .is_some_and(|row| crate::epics::is_epic(&row));
        if !was_epic {
            bail!("edit does not turn a row into an epic: a new epic is an add (`notes ptask {name} add \"epic(<system>): <outcome>\"`), which a session's goes through intake, so nothing was edited");
        }
    }
    Ok(())
}

/// `edit` keeps a row's `#of/` ([`md::retext_task`]), so a `--text` naming another parent would
/// be dropped in silence: refused, with the command that does re-parent.
pub(super) fn refuse_reparent(row: Option<&str>, name: &str, text: &str) -> Result<()> {
    let kept = row.and_then(|r| md::split_parent(r).1);
    if let (Some(kept), Some(typed)) = (kept, md::split_parent(text).1) {
        if kept != typed {
            bail!("the row is under #of/{kept}, and edit keeps its parent: #of/{typed} in --text would be dropped. Re-parent with `notes ptask {name} tag <id> --remove of/{kept} --add of/{typed}`, so nothing was edited");
        }
    }
    Ok(())
}

/// `edit --detail`: the lines go at the end of the row's block, and the call is done there
/// (`Some(exit code)`) when no new text comes with them.
pub(super) fn write_details(
    p: &Profile,
    log: &Logger,
    name: &str,
    pick: &Pick,
    lane: Lane,
    details: &[String],
    only_details: bool,
) -> Result<Option<i32>> {
    let Some((sheet, content)) = sheet_and_content(p, name)? else {
        bail!("'{name}' has no task sheet yet");
    };
    let from = sheet::section_of(&content, |l| pick.hits(l));
    let Some(new) = md::append_details(&content, from, |l| pick.hits(l), details) else {
        eprintln!("no open task matches '{pick}' in {name}");
        return Ok(Some(1));
    };
    // Every detail already under the row: nothing to write or record.
    if new == content {
        if only_details {
            println!("already detailed '{pick}'");
            return Ok(Some(0));
        }
        return Ok(None);
    }
    write_sheet(&sheet, &new)?;
    log.info(
        "ptask",
        &format!("detailed in {} ({name})", sheet.display()),
    );
    warn_long(edited_agent_row(&new, |l| pick.hits(l)));
    let row = content.lines().find(|l| pick.hits(l));
    let mut ev = crate::ingest::Event::row(
        "detailed",
        name,
        "",
        lane.name(),
        row.unwrap_or(&pick.to_string()),
    );
    ev.why = Some(details.join("; "));
    crate::ingest::record(p, &ev);
    if only_details {
        println!("detailed '{pick}'");
        return Ok(Some(0));
    }
    Ok(None)
}
