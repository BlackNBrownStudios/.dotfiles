//! cutting a release: sheet rebuild, carry and the window

use super::*;

/// The body of a new sheet: title, the version line, and an empty task section.
pub(super) fn sheet_body(title: &str, ver: &str) -> String {
    format!("{title}\nVersion: {ver} #draft\n\n{}", sheet::skeleton())
}

/// An open version as text, else `v0.0.1` for a sheet that has none yet.
pub(crate) fn version_or_default(cur: Option<V>) -> String {
    cur.map_or_else(|| "v0.0.1".to_string(), fmt_version)
}

/// The sheet to release, ADOPTING a task sheet that never got a `Version:` line.
///
/// `sheet_path` accepts `README.md` only when it declares a version, so a sheet that grew
/// organically - a `## Tasks` with no version line above it - cannot release until adopted.
///
/// The version is not invented: it opens at the next patch after the highest note in
/// `versions/`. A `Version:` line names the version currently OPEN, not the last one
/// frozen, so seeding at the max would re-open a version already frozen and the next release
/// would write a second, different note over it. Nothing is adopted that is not already
/// being used as a task sheet.
pub(super) fn sheet_to_release(dir: &Path, log: &Logger) -> Result<Option<PathBuf>> {
    if let Some(s) = sheet_path(dir) {
        return Ok(Some(s));
    }
    let readme = dir.join("README.md");
    let Ok(content) = fs::read_to_string(&readme) else {
        return Ok(None);
    };
    if !sheet::has_tasks(&content) || sheet_version(&content).is_some() {
        return Ok(None);
    }
    // The SAME number `--version-of` reports. Deriving it twice is how the two drift apart.
    let ver = fmt_version(open_version(dir).unwrap_or((0, 0, 1)));
    // Under the title line, so the sheet matches what `sheet_body` writes.
    let mut lines: Vec<String> = content.lines().map(str::to_string).collect();
    let at = usize::from(!lines.is_empty());
    lines.insert(at, format!("Version: {ver}"));
    md::write_atomic(&readme, &format!("{}\n", lines.join("\n")))?;
    let msg = format!("adopted {} at {ver}", readme.display());
    log.info("projects", &msg);
    println!("adopted {} onto the sheet model at {ver}", readme.display());
    Ok(Some(readme))
}

/// Why this version cannot close, if it cannot: it still has open rows.
///
/// `None` means the gate is satisfied. Separate from `release` so the rule is testable
/// without a profile or a vault: this is the check that decides whether "released" means
/// "finished", and a check nothing can exercise is a check that quietly stops holding.
pub(super) fn release_blocker(
    content: &str,
    name: &str,
    cur: V,
    next: V,
    ix: &crate::epics::Index,
) -> Option<String> {
    let open = gated_rows(content, cur, ix);
    if open.is_empty() {
        return None;
    }
    let listed = open
        .iter()
        .map(|(_, l)| format!("  {}", l.trim()))
        .collect::<Vec<_>>()
        .join("\n");
    Some(format!(
        "{} has {} open task(s) - a version does not close until its work is done:\n{listed}\n\n\
         finish them, or move them forward:\n  \
         notes ptask {name} move \"<word from the task>\" --to {}\n\
         override with --force",
        fmt_version(cur),
        open.len(),
        fmt_version(next)
    ))
}

/// The open rows a release of `cur` gates on and carries: the open version's, less an untagged
/// epic. An untagged epic spans releases, so it never holds one up or collects `carried:N`;
/// one tagged for a release is a promise for it and gates like any row.
pub(crate) fn gated_rows<'a>(
    content: &'a str,
    cur: V,
    ix: &crate::epics::Index,
) -> Vec<(usize, &'a str)> {
    sheet::current_rows(content, Some(cur))
        .into_iter()
        .filter(|(_, l)| ix.counts(l))
        .collect()
}

/// A row carried this many times is flagged as stale on a release: work that slides release after
/// release is work nobody is doing, and the answer is to cut it or re-plan it, not to carry it
/// forever.
pub(super) const STALE_CARRIES: u32 = 3;

/// Bump the `carried:N` counter in a task line's marker comment, opening it at 1 when the line
/// has none. Returns the new line and N. Lives in the one marker comment the line already
/// carries (`id:`, `ask:`, `pr:`), so readers of those keys keep working.
pub(super) fn bump_carried(line: &str) -> (String, u32) {
    let t = line.trim_end();
    if let (Some(i), true) = (t.rfind("<!--"), t.ends_with("-->")) {
        let mut n = None;
        let toks: Vec<String> = t[i + 4..t.len() - 3]
            .split_whitespace()
            .map(|tok| {
                match tok
                    .strip_prefix("carried:")
                    .and_then(|v| v.parse::<u32>().ok())
                {
                    Some(k) if n.is_none() => {
                        n = Some(k + 1);
                        format!("carried:{}", k + 1)
                    }
                    _ => tok.to_string(),
                }
            })
            .collect();
        if let Some(n) = n {
            return (format!("{}<!-- {} -->", &t[..i], toks.join(" ")), n);
        }
    }
    (md::add_marker(t, "carried:1"), 1)
}

/// Aim every open row (`[ ]` and `[/]`) of the version `cur` at `next`: retagged `#<next>` in
/// place, with its carry counter bumped. Returns the new content and the carried lines with
/// their counts.
///
/// This is what lets a tagged version close without leaving its unfinished work unaccounted
/// for: the gate then passes honestly, and the frozen note lists what was carried.
pub(super) fn carry_open(
    content: &str,
    cur: V,
    next: V,
    ix: &crate::epics::Index,
) -> (String, Vec<(String, u32)>) {
    let rows: Vec<usize> = gated_rows(content, cur, ix)
        .into_iter()
        .map(|(n, _)| n - 1)
        .collect();
    carry_rows(content, &rows, next)
}

/// The agent board's side of [`carry_open`]: every open board row tagged for `cur` or an earlier
/// release, aimed at `next` the same way. An untagged board row follows the sheet's version by
/// staying where it is, so only a tag strands a row; `<= cur` also carries a row an earlier cut
/// left on its closed version, so the next cut clears what was stranded before this fix (ar-5321).
pub(super) fn carry_board(content: &str, cur: V, next: V) -> (String, Vec<(String, u32)>) {
    let rows: Vec<usize> = sheet::open_rows(content)
        .into_iter()
        .filter(|(_, l)| sheet::target(l).is_some_and(|t| t <= cur))
        .map(|(n, _)| n - 1)
        .collect();
    carry_rows(content, &rows, next)
}

/// `content` with each of `rows` (0-based) retagged `#<next>` and its carry counter bumped.
pub(super) fn carry_rows(content: &str, rows: &[usize], next: V) -> (String, Vec<(String, u32)>) {
    if rows.is_empty() {
        return (content.to_string(), Vec::new());
    }
    let mut lines: Vec<String> = content.lines().map(str::to_string).collect();
    let mut moved: Vec<(String, u32)> = Vec::new();
    for &i in rows {
        // `next` becomes the open version on this release, so #urgent is still legal there.
        let (retagged, _) = crate::project_sweep::retag(lines[i].trim_end(), next, true);
        let (line, n) = bump_carried(&retagged);
        lines[i].clone_from(&line);
        moved.push((line, n));
    }
    (format!("{}\n", lines.join("\n")), moved)
}

/// An existing frozen note with this close-out appended below it. Only the sections are
/// kept from `stamped`: the note already carries its own title and version head, and a second
/// `Version:` line inside it would be read as the note's version by anything scanning for one.
pub(super) fn append_closeout(prior: &str, stamped: &str, date: &str) -> String {
    let body = stamped
        .lines()
        .skip_while(|l| !l.starts_with("## "))
        .collect::<Vec<_>>()
        .join("\n");
    format!("{}\n\n## Close-out {date}\n\n{body}\n", prior.trim_end())
}

/// The closed rows of `cur` in a sheet's `## Tasks`, each with the lines indented under it: what
/// [`rebuild_sheet`] freezes. A closed row aimed at a later release waits for that release.
pub(super) fn closed_rows(content: &str, cur: V) -> Vec<std::ops::Range<usize>> {
    let lines: Vec<&str> = content.lines().collect();
    let Some(span) = md::section_span(&lines, sheet::TASKS) else {
        return Vec::new();
    };
    project_tasks::done_rows(content)
        .into_iter()
        .filter(|r| span.contains(&r.start) && !sheet::is_later(lines[r.start], Some(cur)))
        .collect()
}

/// Write the rows an earlier tag shipped ([`crate::shipped::sort`]) to that tag's version note,
/// under `## <section>`, through the one writer of rolled-off rows.
pub(super) fn ship_earlier(
    dir: &Path,
    name: &str,
    earlier: &std::collections::BTreeMap<V, Vec<Vec<String>>>,
    section: &str,
) -> Result<()> {
    for (v, blocks) in earlier {
        project_tasks::archive_blocks(dir, name, Some(*v), section, blocks)?;
        println!(
            "{} closed row(s) shipped in {}: moved to its version",
            blocks.len(),
            fmt_version(*v)
        );
    }
    Ok(())
}

/// The agent board's closed rows of `cur`, sorted as the sheet's are for the tag closing it
/// (`(tag, next)`), before [`release_agent_board`] archives the rest under the tag.
pub(super) fn sort_agent_board(
    dir: &Path,
    name: &str,
    cur: V,
    (tag, next): (V, V),
    family: &crate::shipped::Family,
) -> Result<()> {
    let board = crate::agent_sheet::sheet_path(dir);
    let Ok(content) = fs::read_to_string(&board) else {
        return Ok(());
    };
    let rows = project_tasks::done_rows_of(&content, Some(cur));
    let s = sort_by_tag(dir, &content, &rows, (tag, next), family, "agent board");
    if s.content == content {
        return Ok(());
    }
    ship_earlier(
        dir,
        name,
        &s.earlier,
        project_tasks::archive_section(crate::agent_sheet::Lane::Agent),
    )?;
    md::write_atomic(&board, &s.content)
}

/// The closed rows already in the open version's agent note `path`, both lanes' sections, sorted
/// for the tag closing it as the board's are: a row closes into the note as it lands, before any
/// tag, so one a later tag or none holds moves to the note of `next`, and one an earlier tag
/// shipped to that tag's. A dropped row shipped nothing and stays. The rows' new notes are
/// written first: a failure leaves a row in both, and a re-run writes a row with an id once
/// (`archive_blocks`). Why: v0.5.7 of the playground froze 66 rows merged after its tag (ar-5591).
pub(super) fn sort_agent_note(
    dir: &Path,
    name: &str,
    path: &Path,
    (tag, next): (V, V),
    family: &crate::shipped::Family,
) -> Result<()> {
    use crate::shipped::Place;
    let Ok(note) = fs::read_to_string(path) else {
        return Ok(());
    };
    let lines: Vec<&str> = note.lines().collect();
    let versions = dir.join("versions");
    let has_note = |v: V| versions.join(format!("{}.md", fmt_version(v))).exists();
    let mut cut: Vec<std::ops::Range<usize>> = Vec::new();
    for lane in [
        crate::agent_sheet::Lane::Agent,
        crate::agent_sheet::Lane::Human,
    ] {
        let section = project_tasks::archive_section(lane);
        let Some(span) = md::section_span(&lines, section) else {
            continue;
        };
        let mut earlier: std::collections::BTreeMap<V, Vec<Vec<String>>> = Default::default();
        let mut waiting: Vec<Vec<String>> = Vec::new();
        // A section's rows are read in the section alone, so no brief runs past its end.
        let body = lines[span.clone()].join("\n");
        for r in project_tasks::done_rows(&body)
            .into_iter()
            .map(|r| span.start + r.start..span.start + r.end)
            .filter(|r| !md::is_dropped(lines[r.start]))
        {
            let block: Vec<String> = lines[r.clone()].iter().map(|l| l.to_string()).collect();
            match crate::shipped::place(family.row(lines[r.start]), tag, has_note) {
                Place::Earlier(v) => earlier.entry(v).or_default().push(block),
                Place::Waits => waiting.push(block),
                Place::Stays => continue,
            }
            cut.push(r);
        }
        ship_earlier(dir, name, &earlier, section)?;
        if !waiting.is_empty() {
            project_tasks::archive_blocks(dir, name, Some(next), section, &waiting)?;
            println!(
                "agent note: {} closed row(s) not in {}: moved to {}",
                waiting.len(),
                fmt_version(tag),
                fmt_version(next)
            );
        }
    }
    if cut.is_empty() {
        return Ok(());
    }
    md::write_atomic(path, &project_tasks::cut_rows(&note, &cut))
}

/// The sheet's side of [`sort_by_tag`]: `content` with the closed rows of `cur` the tag missed
/// aimed at `next`, and the rows an earlier tag shipped, by version. No family changes nothing.
pub(super) fn sort_sheet(
    dir: &Path,
    content: String,
    (cur, next): (V, V),
    family: Option<(&crate::shipped::Family, V)>,
) -> (String, std::collections::BTreeMap<V, Vec<Vec<String>>>) {
    let Some((f, t)) = family else {
        return (content, Default::default());
    };
    let rows = closed_rows(&content, cur);
    let s = sort_by_tag(dir, &content, &rows, (t, next), f, "sheet");
    (s.content, s.earlier)
}

/// A frozen note's body with the open tasks the release carried to `next` listed under it.
pub(super) fn with_carried(body: String, carried: &[(String, u32)], next: V) -> String {
    if carried.is_empty() {
        return body;
    }
    let list = carried
        .iter()
        .map(|(l, _)| format!("- {}", md::task_text(l).trim()))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "{}\n\nCarried to {}:\n{list}\n",
        body.trim_end(),
        fmt_version(next)
    )
}

/// [`crate::shipped::sort`] of `rows` in `content` for the tag `t` closing a version (rows it
/// missed aim at `next`), against the version notes in `dir`; says how many of `what`'s wait.
pub(super) fn sort_by_tag(
    dir: &Path,
    content: &str,
    rows: &[std::ops::Range<usize>],
    (t, next): (V, V),
    family: &crate::shipped::Family,
    what: &str,
) -> crate::shipped::Sorted {
    let versions = dir.join("versions");
    let s = crate::shipped::sort(
        content,
        rows,
        t,
        next,
        |line| family.row(line),
        |v| versions.join(format!("{}.md", fmt_version(v))).exists(),
    );
    if s.waiting > 0 {
        println!(
            "{what}: {} closed row(s) not in {}: aimed at {} to wait for their tag",
            s.waiting,
            fmt_version(t),
            fmt_version(next)
        );
    }
    s
}

/// Rebuild a sheet for the next version: the closed rows of `cur` go to the frozen note, and
/// everything else stays where it is. Returns `(frozen_note_body, new_sheet_body)`.
///
/// Split out of `release` so it is testable without a profile, a vault or a filesystem:
/// this is the part that can silently eat work, and it is the part that needs the negative
/// controls. An open row never leaves the sheet, `--force` included, and a closed row aimed
/// at a later release waits for that release.
pub(super) fn rebuild_sheet(content: &str, cur: V, next: V) -> (String, String) {
    let cur_s = fmt_version(cur);
    let next_s = fmt_version(next);
    let title = content.lines().next().unwrap_or("# project").to_string();

    let lines: Vec<&str> = content.lines().collect();
    if md::section_span(&lines, sheet::TASKS).is_none() {
        // No task section (a bare sheet): nothing to freeze but the file itself.
        return (content.to_string(), sheet_body(&title, &next_s));
    }
    let closed = closed_rows(content, cur);

    // A target at or below the version being cut is spent: the frozen note keeps the promise
    // it was cut against, and the sheet drops it, so the open version never inherits a
    // date it was not given.
    let spent = target_of(content).filter(|t| t.0 <= cur);
    let promised = spent
        .filter(|t| t.0 == cur)
        .map_or_else(String::new, |t| format!("{TARGET} {}\n", fmt_target(t)));
    let mut frozen = format!(
        "{title}\nVersion: {cur_s}\n{promised}\n## {}\n",
        sheet::TASKS
    );
    for l in closed.iter().flat_map(|r| lines[r.clone()].iter()) {
        frozen.push_str(l.trim_end());
        frozen.push('\n');
    }

    let version = version_line(content, next);
    let head_len = head_lines(content).count();
    let mut sheet: Vec<String> = Vec::with_capacity(lines.len());
    for (i, l) in lines.iter().enumerate() {
        if closed.iter().any(|r| r.contains(&i)) {
            continue;
        }
        let head = l.trim_start();
        if i < head_len && spent.is_some() && head.starts_with(TARGET) {
            continue;
        }
        if i < head_len && head.starts_with("Version:") {
            sheet.push(version.clone());
        } else {
            sheet.push(l.trim_end().to_string());
        }
    }
    (frozen, format!("{}\n", sheet.join("\n")))
}

/// The head `Version:` line naming `v`, with the sheet's stage tag (`#alpha`, `#prod`) kept:
/// the tag is a fact about the project, not the version, and dropping it demoted a `#prod`
/// app to untagged on every release.
pub(crate) fn version_line(content: &str, v: V) -> String {
    let stage = head_lines(content)
        .find_map(|l| l.trim_start().strip_prefix("Version:"))
        .and_then(|rest| rest.trim().split_once(char::is_whitespace))
        .map_or_else(String::new, |(_, tags)| format!(" {}", tags.trim()));
    format!("Version: {}{stage}", fmt_version(v))
}

/// `content` with the head `Version:` line naming `v`, its tags kept.
pub(crate) fn set_version(content: &str, v: V) -> String {
    let line = version_line(content, v);
    let mut in_head = true;
    let mut done = false;
    let lines: Vec<&str> = content
        .lines()
        .map(|l| {
            in_head &= !l.trim_start().starts_with("## ");
            if in_head && !done && l.trim_start().starts_with("Version:") {
                done = true;
                &line
            } else {
                l
            }
        })
        .collect();
    format!("{}\n", lines.join("\n"))
}

/// The `## PRs` section a frozen note ends in: every PR named on the version's closed rows of
/// both lanes, in row order and without repeats. A dropped row shipped nothing, so its PRs are
/// left out. Empty when no row names one.
pub(crate) fn prs_section<'a>(rows: impl IntoIterator<Item = &'a str>) -> String {
    let mut prs: Vec<String> = Vec::new();
    for r in rows.into_iter().filter(|r| !md::is_dropped(r)) {
        for pr in md::pr_refs(r) {
            if !prs.contains(&pr) {
                prs.push(pr);
            }
        }
    }
    if prs.is_empty() {
        return String::new();
    }
    let list: String = prs.iter().map(|p| format!("- pr:{p}\n")).collect();
    format!("\n## PRs\n{list}")
}

/// Cut `## <heading>` out of `content`: its non-blank lines, and the content without the
/// heading or its body. Empty lines and `content` unchanged when it has no such section.
pub(super) fn take_section(content: &str, heading: &str) -> (Vec<String>, String) {
    let lines: Vec<&str> = content.lines().collect();
    let Some(span) = md::section_span(&lines, heading) else {
        return (Vec::new(), content.to_string());
    };
    let rows = lines[span.clone()]
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.trim_end().to_string())
        .collect();
    let mut rest: Vec<&str> = lines[..span.start - 1].to_vec();
    rest.extend(&lines[span.end..]);
    while rest.last().is_some_and(|l| l.trim().is_empty()) {
        rest.pop();
    }
    (rows, format!("{}\n", rest.join("\n")))
}

/// The closed rows of the version `cur` on a project's agent board: what
/// [`release_agent_board`] moves, read before it moves them so the frozen note can list their PRs.
pub(super) fn agent_closed_rows(dir: &Path, cur: V) -> Vec<String> {
    let Ok(content) = fs::read_to_string(crate::agent_sheet::sheet_path(dir)) else {
        return Vec::new();
    };
    let lines: Vec<&str> = content.lines().collect();
    project_tasks::done_rows_of(&content, Some(cur))
        .into_iter()
        .map(|r| lines[r.start].to_string())
        .collect()
}

/// [`carry_board`] on the project's agent board, written when it moved a row. Nothing when there
/// is no board.
pub(super) fn carry_agent_board(dir: &Path, cur: V, next: V) -> Result<Vec<(String, u32)>> {
    let board = crate::agent_sheet::sheet_path(dir);
    let Ok(content) = fs::read_to_string(&board) else {
        return Ok(Vec::new());
    };
    let (out, moved) = carry_board(&content, cur, next);
    if !moved.is_empty() {
        md::write_atomic(&board, &out)?;
    }
    Ok(moved)
}

/// The agent board's half of a release, once the sheet's earlier tags shipped: the board and the
/// version's agent note are sorted by tag ([`sort_agent_board`], [`sort_agent_note`]), then on a
/// carry the board's open rows tagged for this version go forward with the sheet's, so the frozen
/// note lists them and the next window commits them. Both are written before the freeze: a
/// failure after them leaves rows aimed where they go. Returns the rows it carried.
pub(super) fn forward_agent_board(
    dir: &Path,
    name: &str,
    (cur, next): (V, V),
    family: Option<(&crate::shipped::Family, V)>,
    carry: bool,
) -> Result<Vec<(String, u32)>> {
    if let Some((f, t)) = family {
        sort_agent_board(dir, name, cur, (t, next), f)?;
        let note = agent_note_path(dir, &fmt_version(cur));
        sort_agent_note(dir, name, &note, (t, next), f)?;
    }
    if !carry {
        return Ok(Vec::new());
    }
    carry_agent_board(dir, cur, next)
}

/// Close a version on a project's agent board: done rows go to `agent/versions/<cur>.md`.
/// Returns how many, or `None` when there is no board.
///
/// No gate: board rows are the agents' subtasks under the human queue, and the sheet's gate
/// already decided the version is closed. The board carries no `Version:` line, so its untagged
/// open rows move on with the sheet by staying where they are; a carry already aimed its tagged
/// ones at the next version ([`carry_agent_board`]).
pub(super) fn release_agent_board(dir: &Path, name: &str, cur: V) -> Result<Option<usize>> {
    let board = crate::agent_sheet::sheet_path(dir);
    let Ok(content) = fs::read_to_string(&board) else {
        return Ok(None);
    };
    if !sheet::has_tasks(&content) {
        return Ok(None);
    }
    // Notes first, board last: a failure in between leaves rows in both, never neither.
    let (rest, archived) = project_tasks::archive_done_rows(dir, name, Some(cur), &content)?;
    md::write_atomic(&board, &drop_head_version(&rest))?;
    Ok(Some(archived))
}

/// `content` without the `Version:` line in its head (above the first `##`). An agent board
/// follows its sheet's version, so it carries none of its own.
///
/// A head of `title, Version:, blank, link` loses the blank that separated the version from
/// the link too, so a board's head reads `title, link, blank`.
pub(crate) fn drop_head_version(content: &str) -> String {
    let lines: Vec<&str> = content.lines().collect();
    let first_section = lines
        .iter()
        .position(|l| l.trim_start().starts_with("## "))
        .unwrap_or(lines.len());
    let mut kept: Vec<&str> = Vec::with_capacity(lines.len());
    let mut i = 0;
    while i < lines.len() {
        if i < first_section && lines[i].trim_start().starts_with("Version:") {
            let blank_then_head = i + 2 < first_section && lines[i + 1].trim().is_empty();
            i += if blank_then_head { 2 } else { 1 };
            continue;
        }
        kept.push(lines[i]);
        i += 1;
    }
    format!("{}\n", kept.join("\n"))
}

/// Drop a retired `Version:` line from an agent board: `--migrate`'s step for boards that
/// predate following the sheet. Returns what it did, or `None` when already aligned.
pub(super) fn align_agent_board(dir: &Path) -> Result<Option<String>> {
    let board = crate::agent_sheet::sheet_path(dir);
    let Ok(content) = fs::read_to_string(&board) else {
        return Ok(None);
    };
    let dropped = drop_head_version(&content);
    if dropped != content {
        md::write_atomic(&board, &dropped)?;
        return Ok(Some("agent board: dropped its Version line".to_string()));
    }
    Ok(None)
}

/// `notes projects --release <name> [--patch|--minor|--major] [--force]` - close the current
/// version and open the next on the working sheet. With no level the version is numbered by
/// what it holds ([`cut_version`]: the minor above the last frozen one when a feature closed in
/// it) and the next opens as its patch; a level given bumps the next instead.
///
/// 1. **Gate.** A version with open rows does not close: closing one means its work is
///    finished, or a human aimed it elsewhere with `notes ptask <name> move "<q>" --to <ver>`.
///    `--force` is the deliberate override; the rows stay open on the sheet.
/// 2. **Freeze.** The version's closed rows go into `versions/<vX.Y.Z>.md` (never
///    overwriting a frozen one), with a `## PRs` list of every PR named on the closed rows of
///    both lanes, stamped with the epoch that bounds this version's work.
/// 3. **Open.** `Version:` moves to the next version. Rows aimed at it are now current,
///    with nothing to move, because a release is a filter over the one list.
///
/// No sheet means no release: the `Version:` line is the only thing naming the open version.
///
/// `--tag vX.Y.Z` is a release tag closing the version (`agentctl-wave-roll`, for a project
/// its tag owns): the note is named from the tag, never from the sheet, so the lab has one
/// note per tag. A tag at or above the open version freezes the open version's rows as that
/// tag; a tag below it (a hotfix the sheet never planned) gets a note marked
/// [`NO_PLANNED_ROWS`] and the sheet stays open where it is.
#[allow(clippy::too_many_arguments)]
pub fn release(
    p: &Profile,
    log: &Logger,
    name: &str,
    level: Option<Bump>,
    force: bool,
    carry: bool,
    next_at: Option<&str>,
    renumber: bool,
    tag: Option<&str>,
    family: Option<&crate::shipped::Family>,
) -> Result<()> {
    let dir = project_dir(p, name)?;
    let Some(sheet) = sheet_to_release(&dir, log)? else {
        bail!(
            "{name} has no working sheet to release (no README.md with a `Version: vX.Y.Z` line)"
        );
    };
    let content = fs::read_to_string(&sheet)?;
    let cur = sheet_version(&content)
        .ok_or_else(|| anyhow::anyhow!("no `Version: vX.Y.Z` line on {}", sheet.display()))?;
    let tag = release_tag(tag, renumber)?;
    if let Some(t) = tag.filter(|t| *t < cur) {
        refuse_unplanned_rolls(t, cur, level.is_some() || next_at.is_some() || carry)?;
        return record_unplanned_tag(log, &dir, name, &content, t, cur);
    }
    let ix = crate::epics::Index::of(&dir, Some(cur));
    // A level, `--next` or a tag names the numbers; with none, the version's own epics number
    // it ([`cut_version`]): the cut reads the renumbered sheet, written once the gate passes.
    let named = level.is_some() || next_at.is_some() || renumber || tag.is_some();
    let (cut, feature) = if named {
        (cur, None)
    } else {
        cut_version(&dir, &ix, cur)
    };
    let next = next_version_of(cut, level, next_at, renumber)?;
    check_next_above_tag(tag, next, cut)?;
    // Checked and built in memory here, written only once the gate below passes.
    let renumbered = (cut != cur)
        .then(|| plan_renumber(&dir, name, &content, cur, cut))
        .transpose()?;
    let (content, cur, ix) = match &renumbered {
        None => (content, cur, ix),
        Some(r) => (
            r.content.clone(),
            cut,
            crate::epics::Index::of(&dir, Some(cut)),
        ),
    };
    if let Some(f) = feature {
        println!("bump: minor, a feature closed in {}: {f}", fmt_version(cur));
    }
    // The note's name: the tag that shipped the version, else the version itself.
    let shipped = tag.unwrap_or(cur);
    let today = chrono::Local::now().date_naive();
    let promised = target_of(&content).filter(|t| t.0 == cur);

    // The tag freezes what it shipped: each closed row goes by the first tag containing its
    // commit (`shipped`), so a late close of an earlier tag's work goes to that tag and a merge
    // this tag missed waits for its own. Its moves are written once the gate passes.
    let family = family.zip(tag).filter(|(f, t)| f.has(*t));
    let (content, earlier) = sort_sheet(&dir, content, (cur, next), family);

    // 0. the carry: aim unfinished work forward first, so the gate below passes instead of
    // being overridden.
    let (content, carried) = if carry {
        carry_open(&content, cur, next, &ix)
    } else {
        (content, Vec::new())
    };

    // 1. the gate
    if !force {
        if let Some(why) = release_blocker(&content, name, cur, next, &ix) {
            bail!(why);
        }
    }

    // 2. the freeze
    let (frozen, append) = frozen_note_path(&dir, shipped, carry)?;
    if let Some(r) = &renumbered {
        r.apply(&sheet)?;
    }
    // The window's score, read under the version's own number before anything below moves a row.
    let score = crate::window::scored(&dir, cur, &ix, today, promised)?;
    // Rows an earlier tag shipped go to that tag's version, notes first: a failure before the
    // sheet is written leaves them in both, and a re-run writes each id once.
    ship_earlier(&dir, name, &earlier, project_tasks::SHEET_DONE_ROWS)?;
    let forwarded = forward_agent_board(&dir, name, (cur, next), family, carry)?;
    let carried = [carried, forwarded].concat();
    let (frozen_body, new_sheet) = rebuild_sheet(&content, cur, next);
    // The sheet's rows that already rolled off its Done window wait in the agent note; the
    // version they belong to is this one, so they freeze with the sheet's own.
    let agent_note = agent_note_path(&dir, &fmt_version(cur));
    let note = fs::read_to_string(&agent_note).unwrap_or_default();
    let (rolled, note_rest) = take_section(&note, project_tasks::SHEET_DONE_ROWS);
    let (frozen_body, prs) = frozen_parts(
        frozen_body,
        (shipped, cur, next),
        &rolled,
        &agent_closed_rows(&dir, cur),
        &carried,
    );
    let frozen_body = crate::window::freeze(&dir, cur, &frozen_body, &prs, score.as_deref())?;
    write_frozen(&frozen, append, &frozen_body)?;

    // Frozen first, then the note: a failure in between leaves the rows in both, never neither.
    if !rolled.is_empty() {
        md::write_atomic(&agent_note, &note_rest)?;
    }

    // the agent board follows: its done rows go to the version's note
    let agent = release_agent_board(&dir, name, cur)?;

    // 3. open the next
    md::write_atomic(&sheet, &new_sheet)?;

    report_release(log, name, (cur, next), &frozen, agent);
    open_next_window(&dir, name, (cur, next), today, score.as_deref(), log);
    report_carried(log, name, next, &carried);
    Ok(())
}

/// `--tag vX.Y.Z` read as a version. A tag names the version it closes, so it does not go with
/// `--renumber`, which moves the open version instead.
pub(super) fn release_tag(tag: Option<&str>, renumber: bool) -> Result<Option<V>> {
    match tag {
        None => Ok(None),
        Some(_) if renumber => bail!("--tag and --renumber do not go together"),
        Some(t) => {
            Ok(Some(parse_version(t.trim()).ok_or_else(|| {
                anyhow::anyhow!("--tag wants vX.Y.Z, got '{t}'")
            })?))
        }
    }
}

/// A tag `t` below the open version `cur` rolls nothing, so a bump, a `--next` or a carry
/// (`rolls`) would be silently dropped: refuse them.
pub(super) fn refuse_unplanned_rolls(t: V, cur: V, rolls: bool) -> Result<()> {
    if rolls {
        bail!(
            "--tag {} is below the open version {}: it records a note and rolls nothing, \
             so it takes no bump, --next or carry",
            fmt_version(t),
            fmt_version(cur)
        );
    }
    Ok(())
}

/// The version a release of `cur` opens: `--next` when given (checked by
/// [`next_target_check`]), else `cur` bumped by `level`, else the patch above `cur`. A version
/// is numbered by its own epics when it is cut ([`cut_version`]), so the one after it always
/// opens as a patch.
pub(super) fn next_version_of(
    cur: V,
    level: Option<Bump>,
    next_at: Option<&str>,
    renumber: bool,
) -> Result<V> {
    match next_at {
        None if renumber => bail!("--renumber needs --next vX.Y.Z"),
        None => Ok(next_version(Some(cur), level.unwrap_or(Bump::Patch))),
        Some(v) => {
            let v = parse_version(v.trim())
                .ok_or_else(|| anyhow::anyhow!("--next wants vX.Y.Z, got '{v}'"))?;
            next_target_check(v, cur, renumber)?;
            Ok(v)
        }
    }
}

/// The open version `from` renumbered as `to` before its cut ([`plan_renumber`]): the sheet
/// with its `Version:` line and a `Target:` promised for `from` moved, and the files keyed by
/// the number (its window in `sprints/`, its agent note) to move.
pub(super) struct Renumber {
    pub(super) content: String,
    moves: Vec<(PathBuf, PathBuf)>,
    from: V,
    to: V,
    name: String,
}

/// Check and build a [`Renumber`] of `from` as `to`, writing nothing. It refuses when a file is
/// already at `to` (a frozen note, a window, an agent note), and when a row or a window is aimed
/// at a version above `from` and at or below `to`, which the renumber would fold into this one.
pub(super) fn plan_renumber(
    dir: &Path,
    name: &str,
    content: &str,
    from: V,
    to: V,
) -> Result<Renumber> {
    let (from_s, to_s) = (fmt_version(from), fmt_version(to));
    let refuse = |why: String| {
        anyhow::anyhow!(
            "cannot renumber {name} {from_s} as {to_s}, the minor a feature closed in it makes \
             it: {why}; aim it elsewhere, or name the level (--patch, --minor, --next)"
        )
    };
    let frozen = dir.join("versions").join(format!("{to_s}.md"));
    let moves: Vec<(PathBuf, PathBuf)> = [
        (
            crate::window::sprint_path(dir, from),
            crate::window::sprint_path(dir, to),
        ),
        (agent_note_path(dir, &from_s), agent_note_path(dir, &to_s)),
    ]
    .into_iter()
    .filter(|(src, _)| src.exists())
    .collect();
    let taken = std::iter::once(&frozen).chain(moves.iter().map(|(_, dest)| dest));
    if let Some(dest) = taken.into_iter().find(|p| p.exists()) {
        return Err(refuse(format!("{} already exists", dest.display())));
    }
    let between = |v: V| from < v && v <= to;
    let board = fs::read_to_string(crate::agent_sheet::sheet_path(dir)).unwrap_or_default();
    let aimed = content
        .lines()
        .chain(board.lines())
        .find(|l| l.trim_start().starts_with("- [") && sheet::target(l).is_some_and(between));
    if let Some(row) = aimed {
        return Err(refuse(format!(
            "a row is aimed between them: {}",
            row.trim()
        )));
    }
    let window = crate::window::sprint_path(dir, from);
    let windows = window.parent().map(version_notes).unwrap_or_default();
    if let Some((v, _)) = windows.iter().find(|(v, _)| between(*v)) {
        return Err(refuse(format!(
            "a window is queued for {}",
            fmt_version(*v)
        )));
    }
    let mut renumbered = set_version(content, to);
    if let Some((_, on)) = target_of(content).filter(|t| t.0 == from) {
        renumbered = set_target_line(&renumbered, Some((to, on)))?;
    }
    Ok(Renumber {
        content: renumbered,
        moves,
        from,
        to,
        name: name.to_string(),
    })
}

impl Renumber {
    /// Write it: each file copied to its new number with the number in its title changed,
    /// then the sheet, then the old files removed, so a failure part way loses nothing.
    pub(super) fn apply(&self, sheet: &Path) -> Result<()> {
        let (from_s, to_s) = (fmt_version(self.from), fmt_version(self.to));
        for (src, dest) in &self.moves {
            let body = fs::read_to_string(src)?;
            let (title, rest) = body.split_once('\n').unwrap_or((&body, ""));
            let title: Vec<&str> = title
                .split(' ')
                .map(|w| if w == from_s { to_s.as_str() } else { w })
                .collect();
            md::write_atomic(dest, &format!("{}\n{rest}", title.join(" ")))?;
        }
        md::write_atomic(sheet, &self.content)?;
        for (src, _) in &self.moves {
            fs::remove_file(src)?;
        }
        println!("renumbered {}: {from_s} -> {to_s}", self.name);
        Ok(())
    }
}

/// The version a tag closes is followed by one above that tag, or the tag would name both.
pub(super) fn check_next_above_tag(tag: Option<V>, next: V, cur: V) -> Result<()> {
    if let Some(t) = tag.filter(|t| next <= *t) {
        bail!(
            "the next version {} is not above the tag {} that closes {}",
            fmt_version(next),
            fmt_version(t),
            fmt_version(cur)
        );
    }
    Ok(())
}

/// `versions/<shipped>.md`, made ready to write, and whether a note is already there to append
/// to. A plain release never touches an existing note. A carry is the release tag closing the
/// version, and a note already there (a migrated changelog) must not block that forever, so it
/// appends the close-out below what is there instead of overwriting it.
fn frozen_note_path(dir: &Path, shipped: V, carry: bool) -> Result<(PathBuf, bool)> {
    let versions = dir.join("versions");
    fs::create_dir_all(&versions)?;
    let frozen = versions.join(format!("{}.md", fmt_version(shipped)));
    let append = frozen.exists();
    if append && !carry {
        bail!(
            "{} already exists — refusing to overwrite a frozen version",
            frozen.display()
        );
    }
    Ok((frozen, append))
}

/// The frozen note's body ahead of its window block, and its `## PRs` list. `body` is
/// [`rebuild_sheet`]'s frozen half; `rolled` are the sheet's closed rows already moved to the
/// agent note, `agent_rows` the agent board's closed rows, `carried` the open rows aimed at `next`.
pub(super) fn frozen_parts(
    body: String,
    (shipped, cur, next): (V, V, V),
    rolled: &[String],
    agent_rows: &[String],
    carried: &[(String, u32)],
) -> (String, String) {
    // A note named from its tag says so in its head too: anything scanning a frozen note for
    // its `Version:` reads the tag, and the version the rows were planned as stays on record.
    let body = if shipped == cur {
        body
    } else {
        named_from_tag(&body, shipped, cur)
    };
    // The frozen body is only `## Tasks` (`rebuild_sheet`), so the end of it is under Tasks.
    let body = if rolled.is_empty() {
        body
    } else {
        format!("{}\n{}\n", body.trim_end(), rolled.join("\n"))
    };
    let prs = prs_section(
        body.lines()
            .filter(|l| l.starts_with("- [") && md::is_checked(l))
            .chain(agent_rows.iter().map(String::as_str)),
    );
    (with_carried(body, carried, next), prs)
}

/// Write `body` to `frozen`: a new file, or with `append` the close-out added below the note
/// already there ([`append_closeout`]).
fn write_frozen(frozen: &Path, append: bool, body: &str) -> Result<()> {
    // Stamp WHEN this version was frozen: that epoch is the boundary between one version's
    // work and the next, and consumers scope "what happened this version" by it. Written
    // here rather than read from the file's mtime, because regenerating an old note's
    // summary rewrites the file and would drag the boundary forward.
    let stamped = format!(
        "{body}\n<!-- rolled: {} -->\n",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    );
    let text = if append {
        let prior = fs::read_to_string(frozen)?;
        let date = chrono::Local::now().format("%Y-%m-%d").to_string();
        append_closeout(&prior, &stamped, &date)
    } else {
        stamped
    };
    // Atomic either way: a crash mid-write must not leave a truncated version note.
    md::write_atomic(frozen, &text)
}

/// Log and print the cut of `cur` to `next`, and the agent board's archived done rows.
fn report_release(
    log: &Logger,
    name: &str,
    (cur, next): (V, V),
    frozen: &Path,
    agent: Option<usize>,
) {
    let next_s = fmt_version(next);
    log.info(
        "projects",
        &format!(
            "{name} {} -> {next_s} (froze {})",
            fmt_version(cur),
            frozen.display()
        ),
    );
    println!(
        "released {name}: {} -> {next_s} (froze {})",
        fmt_version(cur),
        frozen.display()
    );
    if let Some(archived) = agent {
        println!("agent board: {archived} done row(s) archived");
    }
}

/// Log and print the open rows carried to `next`, naming each carried [`STALE_CARRIES`] times or more.
fn report_carried(log: &Logger, name: &str, next: V, carried: &[(String, u32)]) {
    if carried.is_empty() {
        return;
    }
    let next_s = fmt_version(next);
    println!("carried {} open task(s) to {next_s}", carried.len());
    log.info(
        "projects",
        &format!("{name} carried {} to {next_s}", carried.len()),
    );
    for (l, n) in carried.iter().filter(|(_, n)| *n >= STALE_CARRIES) {
        println!("  stale (carried {n}x): {}", md::task_text(l).trim());
    }
}

/// After a cut of `cur`: print its window score, then open `next`'s window, due a cadence from
/// `today`. The cut is already written, so a snapshot that fails warns instead of failing the
/// release, and a project with no agent board gets none made for it (`--commit` opens one).
pub(super) fn open_next_window(
    dir: &Path,
    name: &str,
    (cur, next): (V, V),
    today: chrono::NaiveDate,
    score: Option<&str>,
    log: &Logger,
) {
    if let Some(l) = score {
        println!("window {}: {l}", fmt_version(cur));
    }
    if !agent_dir(dir).is_dir() {
        return;
    }
    let next_s = fmt_version(next);
    let due = today + chrono::Duration::days(cadence_of(dir));
    let ix = crate::epics::Index::of(dir, Some(next));
    match crate::window::record(dir, name, next, today, Some(due), &ix) {
        Ok(Some(n)) => println!(
            "window {next_s}: {n} row(s) committed of capacity {}, due {due}",
            crate::window::capacity(dir, today, Some(due))
        ),
        // A sprint queued behind this one ([`crate::window::queue_sprint`]) opens with its length
        // kept: a roll after its planned start moves the start and cut to now
        // ([`crate::window::open_queued`]). Any other existing snapshot was already recorded.
        Ok(None) => {
            let now = chrono::Local::now().naive_local();
            match crate::window::open_queued(dir, next, now) {
                Ok(Some(cut)) => println!(
                    "window {next_s}: the queued sprint opens, cut {}",
                    cut.format("%Y-%m-%d %H:%M")
                ),
                Ok(None) => println!("window {next_s}: already recorded"),
                Err(e) => eprintln!("warning: window {next_s}: queued sprint not reopened: {e:#}"),
            }
        }
        Err(e) => {
            eprintln!("warning: window {next_s} not recorded: {e:#}");
            log.warn(
                "projects",
                &format!("{name} {next_s} window not recorded: {e:#}"),
            );
        }
    }
}

/// The days between cuts for this project today: its own `[release.windows]` length, else its
/// stage's `[release] cadence_days`.
pub(crate) fn cadence_of(dir: &Path) -> i64 {
    cadence_for_dir(dir, &stage_of(dir).unwrap_or_default())
}

pub(super) fn cadence_for_dir(dir: &Path, stage: &str) -> i64 {
    let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    config::release_shape().cadence_for(name, stage, chrono::Local::now().date_naive())
}

/// `notes projects --commit <name>` - record the rows the open version commits to, for a window
/// that opened before its cut could record it ([`crate::window::record`]). Due on the cadence's
/// day after the last cut, the day `--stats` names in `release.due_on`, or the version's
/// `Target:` day when that comes first ([`crate::window::due_on`]).
/// With `hours`, lock it as a sprint of that many hours instead ([`crate::window::lock_sprint`]),
/// replacing an earlier snapshot; with `queue` too, lock a sprint queued behind the open one:
/// the version it names, or `""` for the one after the last queued ([`crate::window::queue_sprint`]).
/// With `slots`, the sprint locked carries them ([`crate::window::set_slots`]), refused before
/// anything is written when every open sprint's slots would pass the live target.
pub fn commit_window(
    p: &Profile,
    log: &Logger,
    name: &str,
    (hours, slots): (Option<f64>, Option<u32>),
    queue: Option<&str>,
    writer: &crate::project_tasks::Writer,
) -> Result<()> {
    let dir = project_dir(p, name)?;
    // An earlier window is moved into `sprints/` before this one reads or locks it.
    crate::window::migrate_sprints(&dir)?;
    let content = read_or_empty(sheet_path(&dir));
    let cur = sheet_version(&content).ok_or_else(|| match version_parent_dir(&dir) {
        Some(up) => anyhow::anyhow!(
            "{name} has no version of its own: its rows are in {}'s window, so commit that",
            up.file_name()
                .map_or_else(Default::default, |n| n.to_string_lossy())
        ),
        None => anyhow::anyhow!("{name} has no `Version:` line, so no open window"),
    })?;
    if let Some(h) = hours {
        let max = f64::from(crate::window::MAX_SPRINT_MINUTES);
        let minutes = (h * 60.0).round();
        anyhow::ensure!(
            minutes >= 1.0 && minutes <= max,
            "--hours runs from 1 minute to {} hours",
            max / 60.0
        );
        let now = chrono::Local::now().naive_local();
        let target = match queue {
            None | Some("") => None,
            Some(v) => Some(parse_version(v).ok_or_else(|| {
                anyhow::anyhow!("--queue takes a version like v0.5.6, not {v:?}")
            })?),
        };
        let relock = if queue.is_some() { target } else { Some(cur) };
        slots_room(&dir, slots, relock, now)?;
        let l = if queue.is_some() {
            if let Some(t) = target {
                crate::window::refuse_relock(&dir, t, writer)?;
            }
            crate::window::queue_sprint(&dir, name, cur, target, now, minutes as u32)?
        } else {
            crate::window::refuse_relock(&dir, cur, writer)?;
            let ix = crate::epics::Index::of(&dir, Some(cur));
            let l = crate::window::lock_sprint(&dir, name, cur, now, minutes as u32, &ix)?;
            for w in crate::window::follow_cut(&dir, cur, l.cut)? {
                println!(
                    "{name} {}: queued sprint moved to start at the new cut",
                    fmt_version(w)
                );
            }
            l
        };
        let (v, cut) = (fmt_version(l.version), l.cut.format("%Y-%m-%d %H:%M"));
        let queued = if queue.is_some() {
            format!(", queued from {}", l.start.format("%Y-%m-%d %H:%M"))
        } else {
            String::new()
        };
        if let Some(n) = slots {
            crate::window::set_slots(&dir, l.version, n)?;
        }
        let slotted = slots.map_or_else(String::new, |n| format!(", {n} slot(s)"));
        let msg = format!(
            "{name} {v}: {} row(s) committed of capacity {}, cut {cut}{queued}{slotted} (replaced {}; {} pinned row(s) too heavy, left out)",
            l.rows, l.capacity, l.replaced, l.pinned_left_out
        );
        log.info("projects", &msg);
        println!("{msg}");
        extend_focus(&dir, l.cut)?;
        return Ok(());
    }
    let ix = crate::epics::Index::of(&dir, Some(cur));
    let due = crate::window::due_on(last_cut(&dir), cadence_of(&dir), cur, target_of(&content));
    let today = chrono::Local::now().date_naive();
    let v = fmt_version(cur);
    match crate::window::record(&dir, name, cur, today, due, &ix)? {
        Some(n) => {
            let cap = crate::window::capacity(&dir, today, due);
            let due = due.map_or_else(|| "-".to_string(), |d| d.to_string());
            log.info(
                "projects",
                &format!("{name} {v} window: {n} committed of capacity {cap}"),
            );
            println!("{name} {v}: {n} row(s) committed of capacity {cap}, due {due}");
        }
        None => println!("{name} {v} already has its window snapshot"),
    }
    Ok(())
}

/// Refuse a `--slots` lock that would pass the live target, before anything is written: the slots
/// every other project's sprints hold plus this one's, where `relock` (the open version, or the one
/// `--queue` names) holds none of its old ones.
fn slots_room(
    dir: &Path,
    slots: Option<u32>,
    relock: Option<V>,
    now: chrono::NaiveDateTime,
) -> Result<()> {
    let Some(n) = slots else { return Ok(()) };
    let mine = n.max(crate::window::slots_held(dir, relock, now));
    crate::window::slots_fit(others_slots(dir, now)?, mine, live_target()?)
}

/// The slots every other project's sprints hold ([`crate::window::slots_held`]), across every
/// profile, each project read once: what a `--slots` lock of project `dir` adds to.
fn others_slots(dir: &Path, now: chrono::NaiveDateTime) -> Result<u32> {
    let me = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let mut seen = std::collections::HashSet::from([me]);
    let mut held = 0;
    for name in crate::config::all_profile_names()? {
        let Ok(p) = crate::config::resolve(Some(&name)) else {
            continue;
        };
        for (_, summary) in crate::daily::discover_project_dirs(&p) {
            let Some(d) = summary.parent() else { continue };
            if seen.insert(fs::canonicalize(d).unwrap_or_else(|_| d.to_path_buf())) {
                held += crate::window::slots_held(d, None, now);
            }
        }
    }
    Ok(held)
}

/// The live target dispatch fills to now (`fleet-dispatch headroom --json`'s `target`), which the
/// open sprints' slots may not pass. Unreadable is an error, never a default, so no lock
/// oversubscribes it unseen.
fn live_target() -> Result<u32> {
    use anyhow::Context as _;
    let out = std::process::Command::new("fleet-dispatch")
        .args(["headroom", "--json"])
        .output()
        .context(
            "cannot run `fleet-dispatch headroom --json` for the live target --slots fits in",
        )?;
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).with_context(|| {
        format!(
            "`fleet-dispatch headroom --json` printed no JSON (exit {}), so --slots has no live target to fit in",
            out.status
        )
    })?;
    v.get("target")
        .and_then(serde_json::Value::as_u64)
        .and_then(|t| u32::try_from(t).ok())
        .ok_or_else(|| anyhow::anyhow!("`fleet-dispatch headroom --json` has no target, so --slots has no live target to fit in"))
}

/// The marker on a version note written for a tag no sheet version was planned as: a hotfix
/// below the open version. Its note holds no rows, and `notes-roll` skips it when it looks for
/// the previous version's `rolled:` boundary.
pub(crate) const NO_PLANNED_ROWS: &str = "<!-- no-planned-rows -->";
