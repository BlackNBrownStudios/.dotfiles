//! priorities, task text and row details

use super::*;

/// The priority levels, most-urgent first: `(bare-word, #hashtag, lane-heading)`. The SINGLE
/// source of truth, shared by tag detection here, the Focus lane sweep, and the nvim mirror
/// (markdown.lua LANES / PRIORITIES).
pub(crate) const PRIORITIES: [(&str, &str, &str); 4] = [
    ("urgent", "#urgent", "### Urgent"),
    ("high", "#high", "### High"),
    ("normal", "#normal", "### Normal"),
    ("low", "#low", "### Low"),
];

/// A Focus task set aside until its `#due` follow-up: `(#hashtag, lane heading)`. A state, not a
/// priority, so a parked task keeps its priority tag and goes back to that lane when it comes
/// due (`daily::follow_up`). Mirrored by markdown.lua (PARKED).
pub(crate) const PARKED: (&str, &str) = ("#parked", "### Parked");

/// Does `line` carry the [`PARKED`] tag (any case)?
pub(crate) fn is_parked(line: &str) -> bool {
    find_hashtags(line)
        .iter()
        .any(|t| t.eq_ignore_ascii_case(&PARKED.0[1..]))
}

/// `line` without its [`PARKED`] tag, in any case.
pub(crate) fn unpark(line: &str) -> String {
    cut_tags(line, |t| t.eq_ignore_ascii_case(&PARKED.0[1..])).0
}

/// The level a task has when nobody has said otherwise, as an index into [`PRIORITIES`].
///
/// Every task carries a priority. Before this, an untagged task meant "unranked" and the
/// sweep floated it ABOVE `### Urgent` - so a task nobody had thought about outranked one
/// explicitly marked urgent. Normal is the default for real work (`~/.local/src/docs/priority.md`),
/// so an untagged row ranks after `#high` and before `#low` (upkeep, cleanup or FYI).
pub(crate) const DEFAULT_PRIORITY: usize = 2; // #normal

/// The level of a task in `## Focus` that nobody placed in a lane: a line typed or pasted
/// above the lanes, a row added without a tag. Low, not [`DEFAULT_PRIORITY`], because a line
/// turned into a task was never ranked, so it must not sit among the ones that were.
pub(crate) const FOCUS_DEFAULT_PRIORITY: usize = 3; // #low

/// The default priority hashtag (`"#normal"`).
pub fn default_priority() -> &'static str {
    PRIORITIES[DEFAULT_PRIORITY].1
}

/// Give a row headed to `## Focus` the Focus default priority when it carries none. Non-tasks,
/// and the empty `- [ ] ` placeholder, are returned untouched. A sheet row gets no default: an
/// untagged sheet row is untriaged, and triage gives it a real priority.
///
/// The placeholder is the load-bearing exclusion: the sweep re-emits one on every human sheet, so
/// tagging it would make each sweep differ from the one before it and the file would churn
/// forever. Prose is excluded for a simpler reason: it is not a task and cannot have a
/// priority.
pub fn with_focus_priority(line: &str) -> String {
    with_priority(line, PRIORITIES[FOCUS_DEFAULT_PRIORITY].1)
}

pub(super) fn with_priority(line: &str, default: &str) -> String {
    if !is_task(line) || is_empty_unchecked(line) {
        return line.to_string();
    }
    if task_priority(line).is_some() {
        return one_priority(line);
    }
    normalize_tags(&add_tag(line, default))
}

/// A task line with several priority tags (`#urgent #high`, `#low #low`) rewritten to carry
/// only its most urgent one, in canonical place; a line with one or none is returned as is,
/// so a write that runs this never moves a tag nobody doubled. Why: every reader here takes
/// the most urgent, but a reader that takes the first tag would sort the row differently.
pub fn one_priority(line: &str) -> String {
    let mut n = 0;
    for_each_tag(line, |_, tag_start, _, end| {
        let tag = line[tag_start..end].to_lowercase();
        if PRIORITIES.iter().any(|(t, _, _)| *t == tag) {
            n += 1;
        }
    });
    if n > 1 {
        normalize_tags(line)
    } else {
        line.to_string()
    }
}

/// Strip every priority hashtag (`#urgent`/`#high`/`#normal`/`#low`, case-insensitive)
/// from `line`, collapsing the space each one leaves behind, and return the cleaned line
/// plus the single most-urgent tag found (as `#low` etc.), or `None` if the line has none.
/// Tag detection mirrors [`find_hashtags`] (heading marker, glued `#`, and code spans skipped).
pub(super) fn split_priority(line: &str) -> (String, Option<&'static str>) {
    let bytes = line.as_bytes();
    let start = scan_start(line);
    // Byte ranges to cut, each already extended to swallow one adjacent space.
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut best: Option<usize> = None; // index into PRIORITIES (lower = more urgent)
    for_each_tag(line, |hash_at, tag_start, k, end| {
        let Some(rank) = PRIORITIES
            .iter()
            .position(|(t, _, _)| *t == line[tag_start..end].to_lowercase())
        else {
            return;
        };
        spans.push(tag_cut(bytes, start, &spans, hash_at, k, end));
        best = Some(best.map_or(rank, |b| b.min(rank)));
    });

    if spans.is_empty() {
        return (line.to_string(), None);
    }
    let cleaned = apply_cuts(line, &spans);
    (
        cleaned.trim_end().to_string(),
        best.map(|r| PRIORITIES[r].1),
    )
}

/// [`split_priority`] for callers outside this module: the cleaned line plus its most-urgent
/// tag. Exposed because an end-anchored re-implementation elsewhere silently dropped a tag
/// once a release tag started following it.
pub fn split_priority_pub(line: &str) -> (String, Option<&'static str>) {
    split_priority(line)
}

/// The line with every priority tag removed. Pair with [`add_tag`] to change a task's
/// priority: strip, then add, so the new tag lands in the canonical place rather than
/// wherever the old one happened to sit.
pub fn strip_priority_tag(line: &str) -> String {
    split_priority(line).0
}

/// The most-urgent priority tag on a line (`"#urgent"`/`"#high"`/`"#normal"`/`"#low"`), or
/// `None`. Detection matches [`split_priority`] (heading marker, glued `#`, code spans skipped),
/// so the Focus lane sweep buckets exactly the tags the editor colors and cycles.
pub fn task_priority(line: &str) -> Option<&'static str> {
    split_priority(line).1
}

/// `line`'s priority tag as an index into [`PRIORITIES`], or None when it has none.
pub(crate) fn priority_index(line: &str) -> Option<usize> {
    task_priority(line).and_then(|t| PRIORITIES.iter().position(|(_, hash, _)| *hash == t))
}

/// A row's priority as its bare word (`urgent`, `high`, `normal`, `low`): its tag, else the default.
pub(crate) fn priority_word(line: &str) -> &'static str {
    let tag = task_priority(line).unwrap_or(default_priority());
    PRIORITIES
        .iter()
        .find(|(_, t, _)| *t == tag)
        .map_or(PRIORITIES[DEFAULT_PRIORITY].0, |(word, _, _)| word)
}

/// Rewrite a task line's checkbox to `mark` (`' '`, `'/'`, `'x'`) WHATEVER its current
/// state, preserving indentation and everything after the checkbox. Non-task lines, and
/// malformed ones whose `- [` is not closed by a single-character state, pass through
/// unchanged.
///
/// This exists because `[/]` (in-progress, set by the editor's `<leader>t` cycle) is a
/// first-class checkbox state alongside `[ ]` and `[x]`. A caller that closes a task by
/// searching for the literal `- [ ]` silently no-ops on an in-progress task — it matches
/// the open-task filter but contains no `- [ ]` to replace. Route every checkbox mutation
/// through here so that class of bug cannot recur.
pub fn set_checkbox(line: &str, mark: char) -> String {
    if !is_task(line) {
        return line.to_string();
    }
    let indent_end = line.len() - line.trim_start().len();
    let (indent, rest) = line.split_at(indent_end);
    // `is_task` guarantees `rest` opens with `- [`; byte 4 is the closing `]` exactly when
    // the state is a single character. Bytes 0..5 are then all ASCII, so slicing is safe.
    match rest.as_bytes().get(4) {
        Some(b']') => format!("{indent}- [{mark}]{}", &rest[5..]),
        _ => line.to_string(),
    }
}

/// Stamp a task line with its created tag, `#c1026` ([`created_tag`]), and put its date tags
/// in canonical spelling and order: text, created, due, priority last.
///
/// - If the line already has an origin ([`find_since`]: created tag or legacy comment), keep
///   it. Legacy stamps (`(9d) <!-- since:2026-10-17 -->`, `(9d) #c261017`) are rewritten
///   here, so live lines migrate on their next carry. There is no day count any more: the
///   tag is the age, and the cockpit renders it.
/// - Otherwise treat it as a new carry item originating on `origin_if_new`.
/// - A due date in any spelling (`#due1031`, `#due-1031`, `#due261031`, `[2026-10-31]`)
///   becomes `#due1031` ([`due_tag`]).
///
/// A priority tag (`#low` etc.) is normalised to sit last, deduped. The checkbox is kept: an
/// in-progress `[/]` stays in progress across days until the human flips it (2026-11-17).
/// Non-task lines pass through.
pub fn stamp_line(line: &str, today: NaiveDate, origin_if_new: NaiveDate) -> String {
    if !is_task(line) {
        return line.to_string();
    }
    // Lift any priority tag(s) off the whole line first so the stamp lands in front of
    // the single canonical tag rather than behind a buried one.
    let (core, prio) = split_priority(line);
    let origin = find_since(&core, today);
    let due = find_due(&core, today);
    let (core, _) = split_created(&core);
    let (core, _) = split_due(&core);
    let core = strip_due(&core);
    // Already stamped: everything from the first comment on goes, as the overnight carry
    // always has (the legacy since-comment, and a `cu:` marker - see clickup.rs).
    let core = match origin {
        Some(_) => &core[..core.find("<!--").unwrap_or(core.len())],
        None => core.as_str(),
    };
    let mut out = format!(
        "{} {}",
        strip_trailing_day(core),
        created_tag(origin.unwrap_or(origin_if_new), today)
    );
    if let Some(d) = due {
        out = format!("{out} {}", due_tag(d, today));
    }
    match prio {
        Some(tag) => format!("{out} {tag}"),
        None => out,
    }
}

/// `text` cut before its trailing marker comment (`<!-- ... -->` at the end), its tags, stamps and
/// any comment inside the words kept: the words an outbox or Inbox line files as.
pub fn before_marker(text: &str) -> &str {
    let t = text.trim_end();
    match t.rfind("<!--") {
        Some(i) if t.ends_with("-->") => t[..i].trim_end(),
        _ => t,
    }
}

/// `text` with every closed `<!-- ... -->` comment taken out and the gap it leaves one space: a
/// row title as a writer gives it, whose marker only the filing writes. An unclosed `<!--` stays,
/// and a text with no comment comes back as it is.
pub fn without_comments(text: &str) -> String {
    let (mut out, mut rest, mut cut) = (String::new(), text, false);
    while let Some(i) = rest.find("<!--") {
        let Some(j) = rest[i..].find("-->") else {
            break;
        };
        out.push_str(&rest[..i]);
        out.push(' ');
        rest = &rest[i + j + 3..];
        cut = true;
    }
    if !cut {
        return text.to_string();
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Core text of a task line AS THE HUMAN TYPED IT: checkbox, HTML markers, created, due, done,
/// priority and release tags and a legacy trailing day-count stripped, case preserved.
///
/// Split out of [`task_key`] because the two jobs had been sharing one function and the
/// de-duplication job won: `task_key` lower-cases, which is right for matching and wrong for
/// anything shown to a human. The board rendered every row lower-cased for that reason, so
/// `PR #423` read as `pr #423`. Display calls this; matching calls `task_key`.
pub fn task_text(line: &str) -> String {
    let mut t = line.trim();
    if let Some(i) = t.find("<!--") {
        t = t[..i].trim_end();
    }
    // A task's identity is independent of its priority tag (and where it sits), so
    // carried/promoted copies dedupe even if the tag was added or moved. The release tag goes
    // for the same reason and it matters more: without this, `ptask done "<query>"` stops
    // matching a task the moment it is pushed to another release, and the cockpit's
    // done/start/rm silently no-op on it. The created, due, done and backlog tags are stamps, not text,
    // so they go too - FIRST, because a legacy day count is only trailing once the tags
    // behind it (`(3d) #c260531`) are gone.
    let (stripped, _) = split_created(t);
    let (stripped, _) = split_due(&stripped);
    let (stripped, _) = cut_tags(&stripped, is_done_tag);
    let (stripped, _) = split_backlog(&stripped);
    let (stripped, _) = split_priority(&stripped);
    let (stripped, _) = split_version(&stripped);
    let (stripped, _) = split_parent(&stripped);
    let stripped = strip_trailing_day(&stripped);
    let t = stripped.trim();
    // Every checkbox state must strip, including the in-progress `[/]` - otherwise an
    // in-progress task's key carries the checkbox and never matches its open counterpart.
    let t = t
        .strip_prefix("- [ ]")
        .or_else(|| t.strip_prefix("- [/]"))
        .or_else(|| t.strip_prefix("- [x]"))
        .or_else(|| t.strip_prefix("- [X]"))
        .unwrap_or(t);
    t.trim().to_string()
}

/// Replace a task line's text with `text`, keeping everything that is not the text:
/// indentation, the checkbox state (`[/]` included), created, due, priority, release and parent (`#of/`) tags,
/// a legacy trailing day count and the marker comment. Non-task lines pass through unchanged.
///
/// The text [`task_text`] reads is almost always a prefix of the line after the checkbox,
/// with the tags and stamps behind it; then only that prefix is swapped and the rest stays
/// byte for byte. A tag the human typed mid-text is the one case where it is not: the tags
/// and stamps are then rebuilt behind the new text in canonical order.
///
/// This is what `ptask edit` is for: before it, changing a row meant `rm` + `add`, which
/// moved the row to the top of its list, dropped an in-progress mark, and lost any tag the
/// caller forgot to retype.
pub fn retext_task(line: &str, text: &str) -> String {
    // The row keeps its one created stamp: a stamp typed in the new words would ride in front
    // of the old one and leave two (nc-83). A row with none takes the typed one.
    // The parent link is kept the same way: a retyped `#of/` would land beside the kept one.
    let typed = text.trim();
    let text = if split_created(line).1.is_some() {
        cut_tags(typed, |t| is_created_tag(&t.to_lowercase())).0
    } else {
        typed.to_string()
    };
    let text = if split_parent(line).1.is_some() {
        split_parent(&text).0
    } else {
        text
    };
    let text = text.trim();
    if !is_task(line) || text.is_empty() {
        return line.to_string();
    }
    let indent_end = line.len() - line.trim_start().len();
    let (indent, rest) = line.split_at(indent_end);
    // `is_task` guarantees `- [`; byte 4 closes a single-character state (see set_checkbox).
    if rest.as_bytes().get(4) != Some(&b']') {
        return line.to_string();
    }
    let (checkbox, after) = rest.split_at(5);
    let body = after.trim_start();
    let old = task_text(line);
    if let Some(tail) = body.strip_prefix(old.as_str()) {
        return format!("{indent}{checkbox} {text}{tail}");
    }

    let marker = body.find("<!--").map(|i| body[i..].trim_end());
    let before_marker = marker.map_or(body, |m| body[..body.len() - m.len()].trim_end());
    // The day count is trailing only once the tags behind it are gone (`(3d) #c260531 #high`).
    let (bare, created) = split_created(before_marker);
    let (bare, due) = split_due(&bare);
    let (bare, _) = split_priority(&bare);
    let (bare, _) = split_version(&bare);
    let (bare, parent) = split_parent(&bare);
    let no_day = strip_trailing_day(&bare);
    let day = bare[no_day.len()..].trim();
    let mut out = format!("{indent}{checkbox} {text}");
    if !day.is_empty() {
        out = format!("{out} {day}");
    }
    for tag in [created, due].into_iter().flatten() {
        out = format!("{out} #{tag}");
    }
    if let Some(m) = marker {
        out = format!("{out} {m}");
    }
    if let Some(p) = task_priority(before_marker) {
        out = add_tag(&out, p);
    }
    if let Some(w) = version_tag(before_marker) {
        out = add_tag(&out, &w);
    }
    // `task_text` strips the parent link, so a rewrite keeps it the way it keeps the release.
    if let Some(id) = parent {
        out = add_tag(&out, &format!("#of/{id}"));
    }
    out
}

/// Normalised core text of a task line, for de-duplication. Case-folded [`task_text`];
/// every matching path (`ptask done "<query>"`, carryover dedupe) depends on that folding.
/// The `#owner/` tag goes too: a row is the same row whoever owns it, so an owner flip or an
/// intake line stamped `#owner/agent` still twins the row it repeats.
pub fn task_key(line: &str) -> String {
    let owner = crate::agent_sheet::OWNER;
    let (text, _) = cut_tags(&task_text(line), |t| {
        t.get(..owner.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(owner))
    });
    text.trim().to_lowercase()
}

/// Insert `new_lines` directly under `## heading`. If the heading is absent,
/// append a new section at the end.
pub fn insert_under_heading(content: &str, heading: &str, new_lines: &[String]) -> String {
    let target = format!("## {heading}");
    let mut lines: Vec<String> = content.lines().map(|s| s.to_string()).collect();
    if let Some(pos) = lines.iter().position(|l| l.trim() == target) {
        for (k, nl) in new_lines.iter().enumerate() {
            lines.insert(pos + 1 + k, nl.clone());
        }
        let mut out = lines.join("\n");
        out.push('\n');
        out
    } else {
        let mut out = content.trim_end().to_string();
        out.push_str(&format!("\n\n## {heading}\n"));
        for nl in new_lines {
            out.push_str(nl);
            out.push('\n');
        }
        out
    }
}

/// A row's id, the `id:<code>-<n>` token in its marker comment (README "The task row"), e.g.
/// `ar-142`. None when the row has no id yet.
pub fn row_id(line: &str) -> Option<String> {
    marker_token(line, "id:")
        .filter(|id| is_row_id(id))
        .map(str::to_string)
}

/// The value of the first `<key>value` token in a row's trailing marker (`key` ends in `:`).
pub fn marker_token<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let t = line.trim_end().strip_suffix("-->")?;
    t[t.rfind("<!--")? + 4..]
        .split_whitespace()
        .find_map(|tok| tok.strip_prefix(key))
}

/// `line` with every `<key>value` token taken out of its trailing marker (a `key` ending in `:`;
/// any other `key` is one whole token, so `ask` never takes `ask-x`), and the
/// comment itself gone when nothing is left in it. A line without the token comes back as it is.
pub fn remove_marker_token(line: &str, key: &str) -> String {
    let hit = |t: &&str| {
        if key.ends_with(':') {
            t.starts_with(key)
        } else {
            *t == key
        }
    };
    let trimmed = line.trim_end();
    let (Some(i), true) = (trimmed.rfind("<!--"), trimmed.ends_with("-->")) else {
        return line.to_string();
    };
    let inner = &trimmed[i + 4..trimmed.len() - 3];
    if !inner.split_whitespace().any(|t| hit(&t)) {
        return line.to_string();
    }
    let kept: Vec<&str> = inner.split_whitespace().filter(|t| !hit(t)).collect();
    let head = trimmed[..i].trim_end();
    if kept.is_empty() {
        head.to_string()
    } else {
        format!("{head} <!-- {} -->", kept.join(" "))
    }
}

/// True when `s` is shaped like a row id: 2-4 lowercase letters, a hyphen, a number.
pub fn is_row_id(s: &str) -> bool {
    let Some((code, n)) = s.split_once('-') else {
        return false;
    };
    (2..=4).contains(&code.len())
        && code.bytes().all(|b| b.is_ascii_lowercase())
        && !n.is_empty()
        && n.bytes().all(|b| b.is_ascii_digit())
}

/// Cut the first row in `heading`'s section that `pred` matches, with its block (the detail
/// lines and child rows under it, [`row_block_end`]). Returns the content without it, the row
/// line, and the block's other lines with the row's own indent taken off, so they can land
/// under the row at any depth.
pub fn cut_first_block_in_section<P>(
    content: &str,
    heading: &str,
    pred: P,
) -> Option<(String, String, Vec<String>)>
where
    P: Fn(&str) -> bool,
{
    let lines: Vec<&str> = content.lines().collect();
    let idx = section_span(&lines, heading)?.find(|&i| pred(lines[i]))?;
    let end = brief_end(&lines, idx);
    let row = lines[idx];
    let indent = row.len() - row.trim_start().len();
    let block = lines[idx + 1..end]
        .iter()
        .map(|l| l.get(indent..).unwrap_or(l.trim_start()).to_string())
        .collect();
    let mut out: Vec<&str> = lines[..idx].to_vec();
    out.extend_from_slice(&lines[end..]);
    let mut joined = out.join("\n");
    if content.ends_with('\n') && !joined.ends_with('\n') {
        joined.push('\n');
    }
    Some((joined, row.to_string(), block))
}

/// The end (exclusive) of the row starting at `lines[i]`: its detail lines and child rows,
/// every non-blank line after it indented deeper than it is. A child row sits two spaces in
/// (the writers' step), so a task row indented only one space deeper is a sibling with a
/// stray space, and ends the block (a tab is a child's indent, not a stray space). A blank
/// ends it ([`brief_end`], the sheet row's and the inbox line's, reads past one).
pub fn row_block_end(lines: &[&str], i: usize) -> usize {
    block_end(lines, i, false)
}

/// [`row_block_end`] for a task row on a sheet, whose brief can hold a paragraph break: a
/// blank stays in the block when the next non-blank line is still deeper, and ends it
/// otherwise, so the blanks after a block are never part of it.
pub fn brief_end(lines: &[&str], i: usize) -> usize {
    block_end(lines, i, true)
}

pub(super) fn block_end(lines: &[&str], i: usize, blanks: bool) -> usize {
    let depth = |l: &str| l.len() - l.trim_start().len();
    let own = depth(lines[i]);
    let inside = |l: &str| {
        depth(l) > own && !(is_task(l) && depth(l) == own + 1 && l[own..].starts_with(' '))
    };
    let mut end = i + 1;
    while end < lines.len() {
        let skip = if !lines[end].trim().is_empty() {
            0
        } else if blanks {
            lines[end..]
                .iter()
                .position(|l| !l.trim().is_empty())
                .unwrap_or(lines.len() - end)
        } else {
            break;
        };
        match lines.get(end + skip) {
            Some(l) if inside(l) => end += skip + 1,
            _ => break,
        }
    }
    end
}

/// The lines of the block under the row at index `i` (its details and children, up to a blank
/// line, [`row_block_end`]), trimmed.
pub fn row_details(lines: &[&str], i: usize) -> Vec<String> {
    lines[i + 1..row_block_end(lines, i)]
        .iter()
        .map(|d| d.trim().to_string())
        .collect()
}

/// The brief under the sheet task row at index `i` ([`brief_end`]): what `notes board --json`
/// reports as `details`. Each line comes back without the row's indent and the writers'
/// two-space step, so a nested list or a code block keeps its shape; a blank line comes back
/// empty, and trailing whitespace is dropped.
pub fn brief_details(lines: &[&str], i: usize) -> Vec<String> {
    let strip = lines[i].len() - lines[i].trim_start().len() + 2;
    lines[i + 1..brief_end(lines, i)]
        .iter()
        .map(|d| {
            let d = d.trim_end();
            let lead = d.len() - d.trim_start_matches(' ').len();
            let rest = &d[lead.min(strip)..];
            // A line indented with a tab alone, which the writers never produce, loses it as
            // before; a tab after the step is the brief's own (a Makefile recipe) and stays.
            unescape_task(if lead == 0 {
                rest.trim_start_matches('\t')
            } else {
                rest
            })
        })
        .collect()
}

/// A brief line that reads as a task row (`- [ ] P1 one`, a plan's checklist) written as
/// `- \[ ] P1 one`, so the sheet's parser never takes it for a row of its own: written by
/// [`brief_lines`], read back by [`brief_details`] as it went in. Markdown shows both alike.
pub(super) fn escape_task(line: &str) -> String {
    if is_task(line) {
        let at = line.len() - line.trim_start().len() + 2;
        format!("{}\\{}", &line[..at], &line[at..])
    } else {
        line.to_string()
    }
}

pub(super) fn unescape_task(line: &str) -> String {
    let at = line.len() - line.trim_start().len();
    match line[at..].strip_prefix("- \\[") {
        Some(rest) if is_task(&format!("- [{rest}")) => format!("{}- [{rest}", &line[..at]),
        _ => line.to_string(),
    }
}

/// `text` with the indent its non-blank lines share taken off, so a block typed under a row
/// ("title\n  more") lands as the detail `more` and keeps its own shape below that.
pub fn dedent(text: &str) -> String {
    let lead = |l: &str| l.len() - l.trim_start_matches(' ').len();
    let common = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(lead)
        .min()
        .unwrap_or(0);
    text.lines()
        .map(|l| l.get(common..).unwrap_or("").trim_end_matches('\r'))
        .map(|l| if l.trim().is_empty() { "" } else { l })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The detail lines for a row at `indent`: each of `details` two spaces deeper, as written. A
/// detail is one line; a newline inside one splits it. Blank lines between text lines stay (empty,
/// never whitespace); the ones before the first and after the last go, since nothing reads
/// them back.
pub fn detail_lines(indent: &str, details: &[String]) -> Vec<String> {
    // An empty element is a blank line (`--detail ''`, or a blank entry of a brief read back).
    let lines: Vec<&str> = details
        .iter()
        .flat_map(|d| {
            let mut ls: Vec<&str> = d.lines().collect();
            if ls.is_empty() {
                ls.push("");
            }
            ls
        })
        .map(str::trim_end)
        .collect();
    let text = |l: &&str| !l.trim().is_empty();
    let Some(first) = lines.iter().position(text) else {
        return Vec::new();
    };
    let last = lines.iter().rposition(text).unwrap_or(first);
    let mut out: Vec<String> = Vec::new();
    for d in &lines[first..=last] {
        if d.trim().is_empty() {
            // One blank is a paragraph break; a run of them would not survive the sheet's own
            // tidy of blank runs, so it is one here.
            if out.last().is_some_and(|p| !p.is_empty()) {
                out.push(String::new());
            }
        } else {
            out.push(format!("{indent}  {d}"));
        }
    }
    out
}

/// Add `details` as indented lines at the end of the block of the first row in `## heading`
/// that `pred` accepts (after its existing detail lines and children). A detail whose lines the
/// block already holds in a run, or an earlier detail of the same call wrote, is left out, so a
/// writer that sends one symptom on every pass (fleet-triage's reopen and grouped rows) adds it
/// once (ar-9703 held one reopen line four times). Content unchanged when every detail is there.
/// None when the heading is absent or nothing matched.
pub fn append_details<P>(
    content: &str,
    heading: &str,
    pred: P,
    details: &[String],
) -> Option<String>
where
    P: Fn(&str) -> bool,
{
    let lines: Vec<&str> = content.lines().collect();
    let idx = section_span(&lines, heading)?.find(|&i| pred(lines[i]))?;
    let row = lines[idx];
    let indent = &row[..row.len() - row.trim_start().len()];
    let at = brief_end(&lines, idx);
    let mut held: Vec<String> = lines[idx + 1..at]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    let mut fresh: Vec<String> = Vec::new();
    for d in details {
        let run = brief_lines(indent, std::slice::from_ref(d));
        if !run.is_empty() && held.windows(run.len()).any(|w| w == run.as_slice()) {
            continue;
        }
        held.extend(run);
        fresh.push(d.clone());
    }
    let new = brief_lines(indent, &fresh);
    if new.is_empty() {
        return Some(content.to_string());
    }
    let mut out: Vec<String> = lines.iter().map(|s| (*s).to_string()).collect();
    for (k, d) in new.into_iter().enumerate() {
        out.insert(at + k, d);
    }
    Some(rejoin(content, out))
}

/// [`detail_lines`] for a row's brief on a sheet: a line that would read as a task row is
/// escaped ([`escape_task`]), so a brief holding a checklist adds no rows. The inbox writers
/// keep [`detail_lines`], whose nested asks are rows on purpose.
pub fn brief_lines(indent: &str, details: &[String]) -> Vec<String> {
    let step = indent.len() + 2;
    detail_lines(indent, details)
        .into_iter()
        .map(|l| {
            if l.is_empty() {
                l
            } else {
                format!("{}{}", &l[..step], escape_task(&l[step..]))
            }
        })
        .collect()
}

/// Replace the brief of the first row in `## heading` that `pred` accepts with `details`: its
/// own detail lines go and the new ones follow the row line, while its child rows, each with
/// its own block, stay in order after them. None when the heading is absent or nothing matched.
pub fn replace_brief<P>(content: &str, heading: &str, pred: P, details: &[String]) -> Option<String>
where
    P: Fn(&str) -> bool,
{
    let lines: Vec<&str> = content.lines().collect();
    let idx = section_span(&lines, heading)?.find(|&i| pred(lines[i]))?;
    let row = lines[idx];
    let indent = &row[..row.len() - row.trim_start().len()];
    let end = brief_end(&lines, idx);
    let mut out: Vec<String> = lines[..=idx].iter().map(|s| (*s).to_string()).collect();
    out.extend(brief_lines(indent, details));
    let mut j = idx + 1;
    while j < end {
        if is_task(lines[j]) {
            let child_end = brief_end(&lines, j).min(end);
            out.extend(lines[j..child_end].iter().map(|s| (*s).to_string()));
            j = child_end;
        } else {
            j += 1;
        }
    }
    out.extend(lines[end..].iter().map(|s| (*s).to_string()));
    Some(rejoin(content, out))
}

pub(super) fn rejoin(content: &str, out: Vec<String>) -> String {
    let mut joined = out.join("\n");
    if content.ends_with('\n') && !joined.ends_with('\n') {
        joined.push('\n');
    }
    joined
}
