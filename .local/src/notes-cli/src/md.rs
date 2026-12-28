//! Shared markdown + task-line helpers. These are the historically fragile bits
//! (section extraction, day-count stamping) so they carry unit tests.

use anyhow::{Context, Result};
use chrono::{Datelike, Duration, NaiveDate, Weekday};
use std::path::Path;

mod rows;
pub use rows::*;

/// An open task matching `query` (already lower-cased) by normalised text: the one predicate
/// `done`, `start` and `rm` share in `project_tasks` and `focus`, so they never disagree about
/// what is selectable.
pub fn is_match(line: &str, query: &str) -> bool {
    is_open_task(line) && task_key(line).contains(query)
}

/// A `YYYY-MM-DD` test date; panics on any other text.
#[cfg(test)]
pub(crate) fn date(s: &str) -> NaiveDate {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
}

/// `s` in kebab case: lowercase ASCII letters and digits, every other run one `-`, none at
/// either end; empty when `s` has no letter or digit.
pub fn kebab(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.truncate(out.trim_end_matches('-').len());
    out
}

/// FNV-1a of `s` as 16 hex digits: the compare-and-swap base a page reads and sends back
/// (`notes show` and `notes put`, `notes outbox show` and `put`). Stable across builds, so a hash
/// a page read with one `notes` still matches after an upgrade.
pub fn fnv1a(s: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// Atomically write `contents` to `path`: stage into a sibling `.<name>.tmp` file, then
/// `rename` it over the target. The rename is atomic on POSIX, so a concurrent reader (a
/// daily note open in Nvim, the session preflight, another `notes` run) never observes a
/// half-written file - it sees either the old bytes or the new ones, never a torn mix.
///
/// This is the CLI half of the "don't clobber my open buffer" fix: the editor half is
/// `autoread` + the `checktime` autocmd, which reloads the buffer once the new bytes land.
/// The temp file is a sibling (same directory/filesystem) so the rename stays within one
/// filesystem - a cross-device rename would fail.
pub fn write_atomic(path: &Path, contents: &str) -> Result<()> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let stem = path.file_name().and_then(|n| n.to_str()).unwrap_or("note");
    // PID keeps concurrent `notes` invocations from staging into the same temp file.
    let tmp = dir.join(format!(".{stem}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, contents)
        .with_context(|| format!("staging temp write {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| {
        // Best-effort cleanup so a failed rename doesn't litter the vault with temp files.
        let _ = std::fs::remove_file(&tmp);
        format!(
            "atomically renaming {} -> {}",
            tmp.display(),
            path.display()
        )
    })?;
    Ok(())
}

/// An exclusive `flock` on a lock file, released when dropped (the descriptor closes).
pub(crate) struct FileLock(#[allow(dead_code)] std::fs::File);

/// Take an exclusive `flock` on `path`, creating it and its directory, waiting for any holder.
/// The read-modify-write writers (`notes outbox`, `notes ptask`) hold one around each change,
/// so two writers never interleave a read and a write and lose one of the two.
pub(crate) fn lock_file(path: &Path) -> Result<FileLock> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .with_context(|| format!("opening lock {}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        // SAFETY: flock on a descriptor this function owns; the lock ends when `f` closes.
        if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) } != 0 {
            anyhow::bail!(
                "locking {}: {}",
                path.display(),
                std::io::Error::last_os_error()
            );
        }
    }
    Ok(FileLock(f))
}

/// Marks the start of a generated rollup block inside a section (today: only `## Focus`).
/// Everything from this line to the end of the section is MIRRORED FROM ANOTHER PROFILE,
/// not authored here, and `capture` ends the section at it.
///
/// That boundary is what keeps generated content from being mistaken for the user's own:
/// carry-forward (`daily::create_note`) would otherwise promote another profile's tasks
/// into this note's Focus overnight, and `summarize` would fold them into the append-only
/// continuous log permanently. Both read through `capture`, so both are fixed here rather
/// than at each call site.
pub use agent_core::lines::ROLLUP_START;

/// The daily note's active-task section, which the focus verbs and the ClickUp bridge edit.
pub const FOCUS: &str = "Focus";

/// 0-based `[start, end)` line indices of the AUTHORED region under `## heading`: the
/// lines after the heading, up to the next `## ` H2, a [`ROLLUP_START`] sentinel, the
/// daily note's link footer (see [`is_footer_rule`]), or EOF.
/// `None` when the heading is absent. Heading match is case-insensitive and tolerant of
/// trailing whitespace; `### ` subsections do NOT end a section (their third byte is `#`,
/// not a space, so they never match the `"## "` prefix).
///
/// THE single place that knows the authored-region boundary rule. Every reader and writer
/// of a note section resolves its bounds here — [`capture`], [`section_lines`],
/// [`section_text`], [`section_numbered`] and [`edit_first_in_section`] are all slice
/// operations over this span. Hand-rolling the walk per call site is what let the read and
/// write paths drift apart (e.g. only the first `## heading` matching here, but a re-armed
/// flag matching a second one there).
pub fn section_span(lines: &[&str], heading: &str) -> Option<std::ops::Range<usize>> {
    let start = lines.iter().position(|l| {
        l.strip_prefix("## ")
            .is_some_and(|rest| rest.trim().eq_ignore_ascii_case(heading))
    })? + 1;
    Some(start..section_end(lines, start))
}

/// Index of the first line at or after `from` that ends a section body (the end half of
/// [`section_span`]'s rule), or `lines.len()`. Public so a sweep that matches its heading
/// by predicate still ends the section exactly where every other reader does.
pub fn section_end(lines: &[&str], from: usize) -> usize {
    (from..lines.len())
        .find(|&i| {
            let l = lines[i];
            l.starts_with("## ") || l.trim() == ROLLUP_START || is_footer_rule(lines, i)
        })
        .unwrap_or(lines.len())
}

/// True when `lines[i]` is the `---` that opens the daily note's link footer: a bare rule
/// whose next line carries a wikilink. Same test as `daily::footer_idx`; the `[[` is what
/// separates it from the `---` that `focus_sweep` writes above `### Done`.
///
/// A section boundary because Focus is the LAST H2 of a daily note (Notes moved above it in
/// #368), so without this the footer sits inside Focus: the sweep strips its `---` as lane
/// scaffold and files the link line as a Focus line, and every `notes today` then appends
/// a fresh footer below it. The rule sits at column 0 (`daily::footer_idx`, datetag.lua): an
/// indented `---` is a row's note.
pub fn is_footer_rule(lines: &[&str], i: usize) -> bool {
    lines[i].trim_end() == "---" && lines.get(i + 1).is_some_and(|n| n.contains("[["))
}

/// Capture the raw lines of the authored region under `## heading`. Returns `None` if the
/// heading is absent, `Some(vec)` (possibly empty) otherwise. Thin wrapper over
/// [`section_span`]; see it for the boundary rule.
pub(crate) fn capture<'a>(content: &'a str, heading: &str) -> Option<Vec<&'a str>> {
    let lines: Vec<&str> = content.lines().collect();
    let span = section_span(&lines, heading)?;
    Some(lines[span].to_vec())
}

/// Authored-region lines paired with their 1-based FILE line number, for callers that need
/// to JUMP to a line rather than just read it (the cross-profile cockpit). Empty when the
/// heading is absent. Same boundary rule as [`section_span`].
pub fn section_numbered<'a>(content: &'a str, heading: &str) -> Vec<(usize, &'a str)> {
    let lines: Vec<&str> = content.lines().collect();
    match section_span(&lines, heading) {
        Some(span) => span.map(|i| (i + 1, lines[i])).collect(),
        None => Vec::new(),
    }
}

/// Rewrite the FIRST line in `## heading`'s authored region satisfying `pred`. `f` returns
/// `Some(new_line)` to replace that line, or `None` to delete it entirely. Returns
/// `(new_content, matched_original_line)`, or `None` when the heading is absent or nothing
/// matched. `content`'s trailing-newline shape is preserved.
///
/// The single mutation path for section edits, so "which lines may I touch?" is answered by
/// [`section_span`] rather than re-derived per verb.
pub fn edit_first_in_section<P, F>(
    content: &str,
    heading: &str,
    pred: P,
    f: F,
) -> Option<(String, String)>
where
    P: Fn(&str) -> bool,
    F: FnOnce(&str) -> Option<String>,
{
    let lines: Vec<&str> = content.lines().collect();
    let idx = section_span(&lines, heading)?.find(|&i| pred(lines[i]))?;
    let matched = lines[idx].to_string();
    let mut out: Vec<String> = lines.iter().map(|s| (*s).to_string()).collect();
    match f(lines[idx]) {
        Some(new_line) => out[idx] = new_line,
        None => {
            out.remove(idx);
        }
    }
    let mut joined = out.join("\n");
    if content.ends_with('\n') && !joined.ends_with('\n') {
        joined.push('\n');
    }
    Some((joined, matched))
}

fn is_comment_only(line: &str) -> bool {
    let t = line.trim();
    t.starts_with("<!--") && t.ends_with("-->")
}

/// Non-empty raw lines of a section (for carry-forward). Inline `<!-- since -->`
/// comments are preserved; only blank lines are dropped.
pub fn section_lines(content: &str, heading: &str) -> Option<Vec<String>> {
    capture(content, heading).map(|lines| {
        lines
            .into_iter()
            .filter(|l| !l.trim().is_empty())
            .map(|l| l.to_string())
            .collect()
    })
}

/// Cleaned section text for summaries: drops comment-only and placeholder lines.
/// Returns `None` if the result is empty or a bare `-`.
pub fn section_text(content: &str, heading: &str) -> Option<String> {
    let lines = capture(content, heading)?;
    // Strip the ClickUp bridge's `<!-- cu:ID -->` marker: it rides on a task line (not a
    // comment-ONLY line), so it survives the filter and would otherwise leak into the
    // human-facing continuous-log summary.
    let kept: Vec<String> = lines
        .into_iter()
        .filter(|l| !is_comment_only(l) && !is_empty_unchecked(l))
        .map(strip_cu_marker)
        .collect();
    let text = kept.join("\n");
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed == "-" {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// A checkbox row: `- [` then a one-character state (` `, `x`, `/`, `~`, ...) then `]`. A
/// link bullet (`- [[page]]`, `- [label](url)`) is not one.
pub fn is_task(line: &str) -> bool {
    let Some(rest) = line.trim_start().strip_prefix("- [") else {
        return false;
    };
    let mut c = rest.chars();
    c.next().is_some() && c.next() == Some(']')
}

pub fn is_checked(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with("- [x]") || t.starts_with("- [X]")
}

/// A task the human marked in progress, `- [/]`.
pub fn is_in_progress(line: &str) -> bool {
    line.trim_start().starts_with("- [/]")
}

/// An OPEN task line: a real task, not checked off, not the empty `- [ ]` placeholder.
/// The shared definition of "something still on the list" — `## Focus` cockpit verbs and
/// the `## Work` job roster must agree on it, so it lives here rather than being spelled
/// out at each call site.
pub fn is_open_task(line: &str) -> bool {
    is_task(line) && !is_checked(line) && !is_empty_unchecked(line)
}

/// The open task a line of text in `## Focus` stands for: a bare bullet loses its marker, a
/// plain line is taken whole. `None` for what is not text to act on: a blank, a task, a
/// heading, a rule or a comment. Mirrored by `loose_task` in markdown.lua.
///
/// A bullet with no text comes back as the empty `- [ ]` slot, which the sweep drops.
pub fn loose_task(line: &str) -> Option<String> {
    let t = line.trim();
    let heading = t.starts_with('#') && t.trim_start_matches('#').starts_with(' ');
    if t.is_empty() || is_task(t) || heading || t.starts_with("---") || t.starts_with("<!--") {
        return None;
    }
    let text = t
        .strip_prefix(['-', '*', '+'])
        .filter(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
        .unwrap_or(t)
        .trim();
    // `* [x] done` is a checklist in another bullet: it keeps its box.
    let has_box = text.starts_with('[') && text.as_bytes().get(2) == Some(&b']');
    Some(if has_box {
        format!("- {text}")
    } else {
        format!("- [ ] {text}")
    })
}

/// `- [ ]` with no text after it.
pub fn is_empty_unchecked(line: &str) -> bool {
    match line.trim().strip_prefix("- [ ]") {
        Some(rest) => rest.trim().is_empty(),
        None => false,
    }
}

/// Parse the ClickUp task id from a trailing `<!-- cu:ID -->` marker, if present. The
/// ClickUp -> Focus bridge (`notes clickup sync`) tags each mirrored task with this so a
/// re-sync updates the same line instead of duplicating it. Note the marker is a
/// same-day signal: `stamp_line` drops any trailing comment on the overnight carry, so the
/// bridge re-attaches it (matching on `task_key` derived from the ClickUp title) each day.
pub fn cu_marker(line: &str) -> Option<String> {
    comment_marker(line, "cu")
}

/// The id of a `<!-- {name}:ID -->` marker on a line (`cu`, the ClickUp bridge's; `session`, an
/// inbox line's writer), `None` when the line has none or it is empty.
pub fn comment_marker(line: &str, name: &str) -> Option<String> {
    let after = line
        .match_indices("<!-- ")
        .find_map(|(i, m)| line[i + m.len()..].strip_prefix(name)?.strip_prefix(':'))?;
    let end = after.find("-->")?;
    let id = after[..end].trim();
    if id.is_empty() {
        None
    } else {
        Some(id.to_string())
    }
}

/// Merge `token` into a task line's trailing `<!-- … -->` marker comment, creating the
/// comment when the line has none:
///
/// ```text
/// - [x] facility save 400 #ai <!-- id:pmp-602 -->   + "pr:1142"
/// - [x] facility save 400 #ai <!-- id:pmp-602 pr:1142 -->
/// ```
///
/// ONE comment per line is the established shape (`id:`, `ask:`, `pr:` all share it), and
/// the cockpit's `ask:`/`id:` readers scan for their own key inside it, so a second
/// `<!-- … -->` appended alongside would still parse but would drift out of sync the first
/// time anything rewrote one of them. A `-->` inside `token` would close the comment early
/// and swallow the rest of the line, so it is neutralised rather than trusted.
pub fn add_marker(line: &str, token: &str) -> String {
    let token = token.replace("-->", "--&gt;");
    let token = agent_core::lines::one_line(&token);
    if token.is_empty() {
        return line.to_string();
    }
    let trimmed = line.trim_end();
    match (trimmed.rfind("<!--"), trimmed.ends_with("-->")) {
        (Some(i), true) => {
            let inner = trimmed[i + 4..trimmed.len() - 3].trim();
            format!("{}<!-- {inner} {token} -->", &trimmed[..i])
        }
        _ => format!("{trimmed} <!-- {token} -->"),
    }
}

/// The inner text of a line's trailing `<!-- ... -->` comment, where `pr:`, `ask:`, `id:` and
/// a `done` proof all live. `None` when it has none or it is empty.
pub fn marker_of(line: &str) -> Option<String> {
    let t = line.trim_end().strip_suffix("-->")?;
    let inner = t[t.rfind("<!--")? + 4..].trim();
    (!inner.is_empty()).then(|| inner.to_string())
}

/// Whether `s` is one PR across repos, `<owner>/<repo>#<N>`: no blank word, no space, no
/// second `/`, and a number. The grammar `agent-queue owner-check --pr` holds too.
pub fn is_pr_ref(s: &str) -> bool {
    s.split_once('#').is_some_and(|(repo, n)| {
        repo.split_once('/').is_some_and(|(o, r)| {
            [o, r]
                .iter()
                .all(|w| !w.is_empty() && !w.contains(char::is_whitespace))
                && !r.contains('/')
        }) && !n.is_empty()
            && n.bytes().all(|b| b.is_ascii_digit())
    })
}

/// The PRs a row's marker names, in order and without repeats: each `pr:<ref>` token with the
/// punctuation a prose proof puts after it taken off (`pr:1226;` -> `1226`,
/// `pr:unity-core#12),` -> `unity-core#12`).
pub fn pr_refs(line: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for tok in marker_of(line).unwrap_or_default().split_whitespace() {
        let Some(r) = tok.strip_prefix("pr:") else {
            continue;
        };
        let r = r.trim_end_matches([')', ',', ';', ':', '.']);
        if !r.is_empty() && !out.iter().any(|o| o == r) {
            out.push(r.to_string());
        }
    }
    out
}

/// Was this row closed undelivered (`drop --why` or `--dup`)? Its stamp is in the marker.
pub fn is_dropped(line: &str) -> bool {
    marker_of(line).is_some_and(|m| {
        m.split_whitespace()
            .any(|t| t == "dropped:" || t.starts_with("dup:"))
    })
}

/// Append `tag` (a bare `#hashtag`) to a task line, BEFORE any trailing marker comment.
///
/// Position is not cosmetic. [`task_text`] truncates at the first `<!--` and only then
/// strips tags, so a tag written past the marker is invisible to every display path: it
/// would survive into board rows, cockpit lines and summaries as raw `#high` text. On the
/// daily note this almost never fires, because few Focus tasks carry a marker. On a project
/// sheet, where every closed row carries `<!-- pr:NNN -->`, it would fire constantly.
///
/// No-op when the line already carries the tag, so a re-sweep cannot double-tag a line.
pub fn add_tag(line: &str, tag: &str) -> String {
    let tag = tag.trim();
    if tag.is_empty() || line.split_whitespace().any(|w| w == tag) {
        return line.to_string();
    }
    append_tag(line, tag)
}

/// [`add_tag`] for a caller that knows the line has no such tag: the word may still be there,
/// quoted in a code span.
pub(crate) fn append_tag(line: &str, tag: &str) -> String {
    let trimmed = line.trim_end();
    match (trimmed.rfind("<!--"), trimmed.ends_with("-->")) {
        (Some(i), true) => format!("{} {tag} {}", trimmed[..i].trim_end(), &trimmed[i..]),
        _ => format!("{trimmed} {tag}"),
    }
}

/// Remove `tag` from a line if it carries it. The inverse of [`add_tag`].
///
/// Whole-token and comma-tolerant, so `#ai` never takes `#aid` with it. Only the text BEFORE a `<!-- ... -->` marker is considered: a tag
/// inside a proof stamp is evidence someone wrote, not routing, and rewriting it would edit
/// the record to satisfy a cosmetic rule.
pub fn drop_tag(line: &str, tag: &str) -> String {
    let trimmed = line.trim_end();
    let (body, marker) = match (trimmed.rfind("<!--"), trimmed.ends_with("-->")) {
        (Some(i), true) => (&trimmed[..i], &trimmed[i..]),
        _ => (trimmed, ""),
    };
    let kept: Vec<&str> = body
        .split_whitespace()
        .filter(|w| w.trim_end_matches(',') != tag)
        .collect();
    if kept.len() == body.split_whitespace().count() {
        return line.to_string();
    }
    // The leading `- [ ]` is whitespace-split like everything else, so rejoining is safe:
    // the indent is not meaningful on a task row and every writer here emits none.
    let rebuilt = kept.join(" ");
    if marker.is_empty() {
        rebuilt
    } else {
        format!("{rebuilt} {marker}")
    }
}

/// Remove a `<!-- cu:ID -->` bridge marker from a line, collapsing the space it leaves behind.
/// No-op when absent. Keeps the ClickUp bridge's machine marker out of human-facing text
/// (summaries) - it is not a comment-ONLY line, so the section-text filter alone would keep it.
pub fn strip_cu_marker(line: &str) -> String {
    let Some(i) = line.find("<!-- cu:") else {
        return line.to_string();
    };
    let rest = &line[i..];
    match rest.find("-->") {
        Some(j) => {
            let head = line[..i].trim_end();
            let tail = rest[j + 3..].trim_start();
            if tail.is_empty() {
                head.to_string()
            } else {
                format!("{head} {tail}")
            }
        }
        None => line.to_string(),
    }
}

/// The origin date a task line carries: its `#c1026` created tag, else the legacy
/// `<!-- since:YYYY-MM-DD -->` comment. The legacy form is still read because archived notes
/// are never rewritten; only live lines migrate, on their next [`stamp_line`]. `today`
/// supplies the year a month-day tag leaves off ([`tag_date`]).
pub fn find_since(line: &str, today: NaiveDate) -> Option<NaiveDate> {
    if let (_, Some(tag)) = split_created(line) {
        return created_date(&tag, today);
    }
    let marker = "since:";
    let i = line.find(marker)?;
    let tail: String = line[i + marker.len()..].chars().take(10).collect();
    NaiveDate::parse_from_str(&tail, "%Y-%m-%d").ok()
}

/// Parse a bracket's inner text as a due date. Accepts a few human-friendly forms
/// (separator `-` or `/`), all requiring an explicit year so bare `[3-4]` prose
/// never false-matches:
///
/// - ISO   `YYYY-MM-DD`      (e.g. `2026-07-02`)
/// - US     `M-D-YY`         (e.g. `7-02-26` -> 2026-07-02)
/// - US     `M-D-YYYY`       (e.g. `7/2/2026`)
///
/// Two-part first group of length 4 means ISO (year-first); otherwise month-first with
/// the year last (US ordering — the author's convention). Returns None on anything
/// that isn't three all-numeric groups with a 2- or 4-digit year.
fn parse_due_token(inner: &str) -> Option<NaiveDate> {
    let sep = if inner.contains('/') { '/' } else { '-' };
    let parts: Vec<&str> = inner.split(sep).collect();
    if parts.len() != 3
        || parts
            .iter()
            .any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let (ys, ms, ds) = if parts[0].len() == 4 {
        (parts[0], parts[1], parts[2]) // ISO YYYY-MM-DD
    } else if parts[2].len() == 2 || parts[2].len() == 4 {
        (parts[2], parts[0], parts[1]) // US M-D-Y → (year, month, day)
    } else {
        return None;
    };
    let mut year: i32 = ys.parse().ok()?;
    if ys.len() == 2 {
        year += 2000;
    }
    NaiveDate::from_ymd_opt(year, ms.parse().ok()?, ds.parse().ok()?)
}

/// Locate the first inline due-date token: returns `(open, close, date)` as byte
/// indices of the `[` and `]`. Skips the `- [ ]`/`- [x]` checkbox and `[[wikilinks]]`
/// (a `[` adjacent to another `[`). Accepts the formats `parse_due_token` handles.
fn find_due_span(line: &str) -> Option<(usize, usize, NaiveDate)> {
    let bytes = line.as_bytes();
    let mut i = 0;
    while let Some(rel) = line[i..].find('[') {
        let open = i + rel;
        let prev_is_bracket = open > 0 && bytes[open - 1] == b'[';
        let next_is_bracket = bytes.get(open + 1) == Some(&b'[');
        if !prev_is_bracket && !next_is_bracket {
            if let Some(crel) = line[open + 1..].find(']') {
                let close = open + 1 + crel;
                let after_is_bracket = bytes.get(close + 1) == Some(&b']');
                let inner = &line[open + 1..close];
                if !after_is_bracket {
                    if let Some(d) = parse_due_token(inner) {
                        return Some((open, close, d));
                    }
                }
            }
        }
        i = open + 1;
    }
    None
}

/// The due date a task line carries: its `#due1031` tag, else the legacy `[YYYY-MM-DD]`
/// bracket token (still read; [`stamp_line`] rewrites it as the tag).
pub fn find_due(line: &str, today: NaiveDate) -> Option<NaiveDate> {
    if let (_, Some(tag)) = split_due(line) {
        return due_date(&tag, today);
    }
    find_due_span(line).map(|(_, _, d)| d)
}

/// Scan one tag body, starting at `tag_start`: the byte just past the `#`.
///
/// Returns `(scan_end, text_end)`. `scan_end` is where the caller's scanner resumes;
/// `text_end` is where the tag TEXT ends once trailing separators are dropped, so
/// `#wedding/` and `#wedding-` both name `wedding`.
///
/// THE one definition of the tag charset, called by both `find_hashtags` and
/// `split_priority`. Widening it in one and not the other would make `notes tags` and the
/// priority lanes disagree about where a tag ends, silently.
///
/// `.` is in the body set so a release tag can name a version verbatim (`#v0.12.1`): one
/// spelling of one id, the same string that runs from `Version:` to
/// `versions/v0.12.1.md` and the git tag. It is in the trailing-trim set too,
/// so a sentence-final `#urgent.` still names `urgent`.
fn tag_span(bytes: &[u8], tag_start: usize) -> (usize, usize) {
    let mut k = tag_start;
    while k < bytes.len()
        && (bytes[k].is_ascii_alphanumeric() || matches!(bytes[k], b'_' | b'-' | b'/' | b'.'))
    {
        k += 1;
    }
    let mut end = k;
    while end > tag_start && matches!(bytes[end - 1], b'/' | b'-' | b'.') {
        end -= 1;
    }
    (k, end)
}

/// Where tag scanning starts: past a leading `##`-style markdown heading marker, so the
/// heading's own `#`s are not read as a tag. `0` when the line has no heading marker.
fn scan_start(line: &str) -> usize {
    let bytes = line.as_bytes();
    let indent_end = line.len() - line.trim_start().len();
    let mut j = indent_end;
    while j < bytes.len() && bytes[j] == b'#' {
        j += 1;
    }
    if j > indent_end && bytes.get(j) == Some(&b' ') {
        j + 1
    } else {
        0
    }
}

/// Walk every inline hashtag on `line`, calling `f(hash_at, tag_start, scan_end, text_end)`.
///
/// THE one tag walker, so the glue rule and the code-span rule have a single definition. Three
/// readers need it (`find_hashtags`, `split_priority`, `split_version`) and a rule applied to two
/// of them would put the third quietly out of step.
///
/// A backtick opens a code span only when another one closes it later on the line; an unpaired
/// one is a literal character. Read as an open span, it hid every tag after it: ar-3263's title
/// had one, so its `#urgent` and `#low` went past the one-priority writer and the doctor.
/// Backticks pair left to right, as in CommonMark, so with an odd count the last one is the
/// literal.
fn for_each_tag(line: &str, mut f: impl FnMut(usize, usize, usize, usize)) {
    let bytes = line.as_bytes();
    let start = scan_start(line);
    let mut in_code = false;
    let mut i = start;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            if in_code || bytes[i + 1..].contains(&b'`') {
                in_code = !in_code;
            }
            i += 1;
            continue;
        }
        if bytes[i] == b'#' && !in_code {
            let prev = if i > 0 { Some(bytes[i - 1]) } else { None };
            let glued = matches!(prev, Some(p)
                if p.is_ascii_alphanumeric() || matches!(p, b'_' | b'/' | b'.' | b'[' | b'#'));
            let tag_start = i + 1;
            if !glued
                && bytes
                    .get(tag_start)
                    .is_some_and(|c| c.is_ascii_alphabetic())
            {
                let (k, end) = tag_span(bytes, tag_start);
                f(i, tag_start, k, end);
                i = k;
                continue;
            }
        }
        i += 1;
    }
}

/// True when `tag` (bare, no `#`) names a version: `v` then three dot-separated numbers.
/// This is what makes a hashtag a RELEASE tag rather than an ordinary one.
pub fn is_version_tag(tag: &str) -> bool {
    let Some(rest) = tag.strip_prefix('v') else {
        return false;
    };
    let mut parts = 0;
    for p in rest.split('.') {
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        parts += 1;
    }
    parts == 3
}

/// Strip every release tag from `line`, collapsing the space each leaves behind, and return the
/// cleaned line plus the FIRST one found (as `#v0.12.1`), or `None`.
///
/// Mirrors [`split_priority`], and for the same reason: a task's identity must not depend on
/// which release it is aimed at, or `ptask done "<query>"` stops matching a task the moment it
/// is retargeted.
pub fn split_version(line: &str) -> (String, Option<String>) {
    let (cleaned, found) = cut_tags(line, is_version_tag);
    (cleaned, found.map(|t| format!("#{t}")))
}

/// True when `tag` (bare, no `#`) names a row's parent: `of/` then a row id (`of/ar-12`).
/// The one link of the epic -> story -> subtask tree; the parent is a field on the child so a
/// move, archive or release carries it.
pub fn is_parent_tag(tag: &str) -> bool {
    tag.strip_prefix("of/").is_some_and(is_row_id)
}

/// Strip a row's `#of/<id>` tags, like [`split_version`], and return the first parent id.
/// A row's identity must not change when it is attached to an epic.
pub fn split_parent(line: &str) -> (String, Option<String>) {
    let (cleaned, found) = cut_tags(line, is_parent_tag);
    (cleaned, found.map(|t| t["of/".len()..].to_string()))
}

/// How a date tag spells its date: month and day, `#c1026` (created) and `#due1031` (due).
/// The year is left off because it is nearly always this one and every task line pays for
/// it; the reader takes the occurrence NEAREST `today` ([`tag_date`]). A date further than
/// [`SHORT_SPAN_DAYS`] from today is written with the year instead (`#due270501`, YYMMDD),
/// and that long form is always read. A tag must start with a letter (`for_each_tag`),
/// hence the `c` (created) and `due` prefixes.
const SHORT_FMT: &str = "%m%d";
const LONG_FMT: &str = "%y%m%d";

/// How far from today a date is still written month-day only. The nearest-occurrence read is
/// exact within half a year; the margin keeps a line that sits uncarried for weeks reading right.
const SHORT_SPAN_DAYS: i64 = 150;

/// The digits a date tag carries for `date`: `MMDD` near `today`, else `YYMMDD`.
fn date_digits(date: NaiveDate, today: NaiveDate) -> String {
    let fmt = if (date - today).num_days().abs() <= SHORT_SPAN_DAYS {
        SHORT_FMT
    } else {
        LONG_FMT
    };
    date.format(fmt).to_string()
}

/// True when `digits` is `MMDD` or `YYMMDD` naming a real day (Feb 29 checked against a leap
/// year). Needs no `today`, so tag detection never depends on the clock.
fn valid_date_digits(digits: &str) -> bool {
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    match digits.len() {
        4 => NaiveDate::parse_from_str(&format!("00{digits}"), LONG_FMT).is_ok(),
        6 => NaiveDate::parse_from_str(digits, LONG_FMT).is_ok(),
        _ => false,
    }
}

/// The date `digits` names: `YYMMDD` as written; `MMDD` in whichever of last, this or next
/// year lies nearest `today`, so `1020` read on 10-26 is overdue and `0103` read on 12-28 is
/// next January.
fn tag_date(digits: &str, today: NaiveDate) -> Option<NaiveDate> {
    if !valid_date_digits(digits) {
        return None;
    }
    if digits.len() == 6 {
        return NaiveDate::parse_from_str(digits, LONG_FMT).ok();
    }
    let (m, d) = (digits[..2].parse().ok()?, digits[2..].parse().ok()?);
    (-1..=1)
        .filter_map(|k| NaiveDate::from_ymd_opt(today.year() + k, m, d))
        .min_by_key(|c| (*c - today).num_days().abs())
}

/// The created tag for `date`, e.g. `#c1026`. THE stamp a task carries for its origin day.
pub fn created_tag(date: NaiveDate, today: NaiveDate) -> String {
    format!("#c{}", date_digits(date, today))
}

/// The date a bare created tag (`c1026`, no `#`) names.
fn created_date(tag: &str, today: NaiveDate) -> Option<NaiveDate> {
    tag_date(tag.strip_prefix('c')?, today)
}

/// The day a task line was created: its first `#cMMDD` tag.
pub fn find_created(line: &str, today: NaiveDate) -> Option<NaiveDate> {
    created_date(&split_created(line).1?, today)
}

/// True when `tag` (bare, no `#`) is a created tag. `notes tags` skips these: one per day
/// would bury every real tag, and `rg '#c10'` is the date search.
pub fn is_created_tag(tag: &str) -> bool {
    tag.strip_prefix('c').is_some_and(valid_date_digits)
}

/// Strip every created tag from `line` and return the cleaned line plus the FIRST one, bare.
pub fn split_created(line: &str) -> (String, Option<String>) {
    let (cleaned, found) = cut_tags(line, is_created_tag);
    (cleaned, found.map(str::to_string))
}

/// The due tag for `date`, e.g. `#due1031`.
pub fn due_tag(date: NaiveDate, today: NaiveDate) -> String {
    format!("#due{}", date_digits(date, today))
}

/// The digits of a bare due tag: `due1031`, also the `due-1031` spelling.
fn due_digits(tag: &str) -> Option<&str> {
    let rest = tag.strip_prefix("due")?;
    let rest = rest.strip_prefix('-').unwrap_or(rest);
    valid_date_digits(rest).then_some(rest)
}

/// The date a bare due tag (`due1031`, no `#`) names.
fn due_date(tag: &str, today: NaiveDate) -> Option<NaiveDate> {
    tag_date(due_digits(tag)?, today)
}

/// True when `tag` (bare, no `#`) is a due tag.
pub fn is_due_tag(tag: &str) -> bool {
    due_digits(tag).is_some()
}

/// Strip every due tag from `line` and return the cleaned line plus the FIRST one, bare.
pub fn split_due(line: &str) -> (String, Option<String>) {
    let (cleaned, found) = cut_tags(line, is_due_tag);
    (cleaned, found.map(str::to_string))
}

/// The done tag for `date`, e.g. `#d261112`: the stamp `notes backlog` gives a checked item it
/// moves under `## Done`. Always `YYMMDD`, never the short form: a Done line is kept for months,
/// so the nearest-`today` read of `MMDD` would put an old one in the wrong year.
pub fn done_tag(date: NaiveDate) -> String {
    format!("#d{}", date.format(LONG_FMT))
}

/// True when `tag` (bare, no `#`) is a done tag.
pub fn is_done_tag(tag: &str) -> bool {
    tag.strip_prefix('d')
        .is_some_and(|d| d.len() == 6 && valid_date_digits(d))
}

/// True when `line` carries a done tag.
pub fn has_done_tag(line: &str) -> bool {
    let mut found = false;
    for_each_tag(line, |_, tag_start, _, end| {
        found |= is_done_tag(&line[tag_start..end]);
    });
    found
}

/// The backlog tag for `date`, e.g. `#b261118`: the day a task entered the backlog, which the
/// 90-day return reads. `YYMMDD` like the done tag, because it is read a quarter later.
pub fn backlog_tag(date: NaiveDate) -> String {
    format!("#b{}", date.format(LONG_FMT))
}

/// True when `tag` (bare, no `#`) is a backlog tag.
pub fn is_backlog_tag(tag: &str) -> bool {
    tag.strip_prefix('b')
        .is_some_and(|d| d.len() == 6 && valid_date_digits(d))
}

/// Strip every backlog tag from `line`; return the cleaned line plus the day the first names.
pub fn split_backlog(line: &str) -> (String, Option<NaiveDate>) {
    let (cleaned, found) = cut_tags(line, is_backlog_tag);
    let date = found.and_then(|t| NaiveDate::parse_from_str(&t[1..], LONG_FMT).ok());
    (cleaned, date)
}

/// The byte range [`cut_tags`] and [`split_priority`] cut for one tag: `#tag` plus one
/// neighbouring space, so no double space is left. A trailing `.` is given back: `-` and `/`
/// are tag noise and go with the tag, but a sentence-final `#high.` keeps its full stop or
/// stripping the tag rewrites the human's prose. The space before is taken when the previous
/// cut has not; a tag glued to the word before it (`?)#c1110`) takes no space, so the words
/// either side stay apart; at the line start, or when the space before is gone, the space
/// after is taken.
fn tag_cut(
    bytes: &[u8],
    start: usize,
    spans: &[(usize, usize)],
    hash_at: usize,
    k: usize,
    end: usize,
) -> (usize, usize) {
    let mut cut_e = k;
    while cut_e > end && bytes[cut_e - 1] == b'.' {
        cut_e -= 1;
    }
    let prev_end = spans.last().map_or(0, |&(_, e)| e);
    let mut cut_s = hash_at;
    let glued = cut_s > start && bytes[cut_s - 1] != b' ';
    if cut_s > start && cut_s > prev_end && !glued {
        cut_s -= 1;
    } else if !glued && bytes.get(cut_e) == Some(&b' ') {
        cut_e += 1;
    }
    (cut_s, cut_e)
}

/// `line` with each `(start, end)` span cut out, in order. A repeated tag (`#c1110 #c1110`)
/// cuts the space the first cut already took, so its span starts before the cursor: clamp it
/// instead of slicing backwards.
fn apply_cuts(line: &str, spans: &[(usize, usize)]) -> String {
    let mut cleaned = String::with_capacity(line.len());
    let mut cursor = 0;
    for &(s, e) in spans {
        let s = s.max(cursor);
        cleaned.push_str(&line[cursor..s]);
        cursor = e.max(s);
    }
    cleaned.push_str(&line[cursor..]);
    cleaned
}

/// Cut every tag `pick` accepts (it is handed the bare tag) out of `line`, collapsing the
/// space each leaves behind, and return the cleaned line plus the first such tag, bare.
/// The shared half of [`split_version`], [`split_parent`], [`split_created`] and [`split_due`]; [`split_priority`] ranks its
/// tags instead of taking the first, so it walks them itself and shares only [`tag_cut`] and [`apply_cuts`].
fn cut_tags(line: &str, pick: impl Fn(&str) -> bool) -> (String, Option<&str>) {
    let bytes = line.as_bytes();
    let start = scan_start(line);
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut found: Option<&str> = None;
    for_each_tag(line, |hash_at, tag_start, k, end| {
        if !pick(&line[tag_start..end]) {
            return;
        }
        if found.is_none() {
            found = Some(&line[tag_start..end]);
        }
        spans.push(tag_cut(bytes, start, &spans, hash_at, k, end));
    });
    if spans.is_empty() {
        return (line.to_string(), None);
    }
    let cleaned = apply_cuts(line, &spans);
    (cleaned.trim_end().to_string(), found)
}

/// Put a task line's tags in canonical order: text, priority, release, then the marker.
///
/// Both tags are found anywhere on the line, so order is not needed for correctness - it is
/// needed for STABILITY. Two paths add tags (a release retag, and a lane inheriting its tag) and
/// they run at different points, so without one canonical order the same task ends up spelled
/// `#high #v0.0.2` or `#v0.0.2 #high` depending on how it got there. That is enough to make
/// the editor and the CLI produce different bytes for the same sheet.
pub fn normalize_tags(line: &str) -> String {
    if !is_task(line) {
        return line.to_string();
    }
    let (no_version, version) = split_version(line);
    let (no_prio, prio) = split_priority(&no_version);
    let mut out = no_prio;
    if let Some(p) = prio {
        out = add_tag(&out, p);
    }
    if let Some(w) = version {
        out = add_tag(&out, &w);
    }
    out
}

/// The release tag on a line (`"#v0.12.1"`), or `None`.
pub fn version_tag(line: &str) -> Option<String> {
    split_version(line).1
}

/// What a tag is for: `Task` tags are row state the system reads (the row grammar in the README,
/// "The task row"), `Topic` tags say what something is about. One `#` syntax, so the kind comes
/// from the name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, clap::ValueEnum)]
pub enum TagKind {
    Topic,
    Task,
}

/// The kind of `tag` (bare, lower-case, no `#`). `p` is `#p:<project>`: the tag charset stops at `:`.
pub fn tag_kind(tag: &str) -> TagKind {
    let task = PRIORITIES.iter().any(|(t, _, _)| *t == tag)
        || matches!(tag, "requested" | "agent" | "p")
        || ["size/", "worker/", "why/", crate::agent_sheet::OWNER]
            .iter()
            .any(|p| tag.starts_with(p))
        || looks_like_tier(tag)
        || is_parent_tag(tag)
        || is_version_tag(tag)
        || is_created_tag(tag)
        || is_due_tag(tag)
        || is_done_tag(tag)
        || is_backlog_tag(tag);
    if task {
        TagKind::Task
    } else {
        TagKind::Topic
    }
}

/// The tier a `#tier/N` hashtag (without its `#`) names, 1 to 3 as `fleet-dispatch` reads it
/// (`row_tier`); None for any other tag, a malformed tier included.
pub fn tier_tag(tag: &str) -> Option<u8> {
    tag.strip_prefix("tier/")
        .and_then(|n| n.parse::<u8>().ok())
        .filter(|n| (1..=3).contains(n))
}

/// A tag that tries to be a tier: `#tier`, `#tier3`, `#tier/x`. Paired with [`tier_tag`]
/// it tells a malformed tier from an unrelated word like `#tierlist`.
pub fn looks_like_tier(tag: &str) -> bool {
    tag.strip_prefix("tier").is_some_and(|r| {
        r.is_empty() || r.starts_with('/') || r.chars().all(|c| c.is_ascii_digit())
    })
}

/// Extract inline `#hashtag` tokens from a line. A tag is `#` followed by a letter,
/// then `[A-Za-z0-9_/.-]*`, so `#wedding`, nested `#wedding/venue` and the dotted
/// `#v0.12.1` release tag all parse. Deliberately skips (mirroring the care
/// `find_due_span` takes with brackets):
///
/// - the leading `##`-style markdown **heading marker** (its text is still scanned);
/// - a `#` glued to the end of a word/number, `_`, `/`, `.`, `[`, or another `#`
///   - covers `foo#bar`, URL fragments `site.com/#top`, and the `[[note#anchor]]`
///     wikilink form;
/// - anything inside a `` `backtick` `` inline-code span.
///
/// Tags are lower-cased for case-insensitive grouping (like `extract_tags`).
pub fn find_hashtags(line: &str) -> Vec<String> {
    find_hashtags_cased(line)
        .into_iter()
        .map(|t| t.to_lowercase())
        .collect()
}

/// [`find_hashtags`] with each tag as written: a tag whose value is data (an ask id, an rbw
/// name in a gate tag) keeps its case.
pub fn find_hashtags_cased(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    for_each_tag(line, |_, tag_start, _, end| {
        out.push(line[tag_start..end].to_string());
    });
    out
}

/// The project a `#p:<project>` tag sends an outbox line to, lower-cased. A bare `#p` or an
/// empty name is no tag. Only the text before the marker comment counts.
pub fn project_tag(line: &str) -> Option<String> {
    let head = line.find("<!--").map_or(line, |i| &line[..i]);
    head.split_whitespace().find_map(project_tag_word)
}

/// The project a single `#p:<name>` word names, trailing punctuation off.
pub(crate) fn project_tag_word(w: &str) -> Option<String> {
    let rest = w.get(..3).filter(|p| p.eq_ignore_ascii_case("#p:"))?;
    let name = w[rest.len()..].trim_end_matches(['.', ',', ';', ':', '-']);
    (!name.is_empty()).then(|| name.to_lowercase())
}

/// `line` without its `#p:<project>` tag, the rest as it was.
pub fn without_project_tag(line: &str) -> String {
    without_words(line, |w| project_tag_word(w).is_some())
}

/// Whether `line` carries an `#agent` word, which files it on the agent board. Only the text
/// before the marker comment counts.
pub fn agent_tag(line: &str) -> bool {
    let head = line.find("<!--").map_or(line, |i| &line[..i]);
    head.split_whitespace().any(is_agent_word)
}

fn is_agent_word(w: &str) -> bool {
    w.eq_ignore_ascii_case("#agent")
}

/// Is `tag` (with or without its `#`) one of the priority words?
pub fn is_priority(tag: &str) -> bool {
    let t = tag.trim_start_matches('#').to_lowercase();
    PRIORITIES.iter().any(|(w, _, _)| *w == t)
}

/// `line` without its `#agent` tag, the rest as it was.
pub fn without_agent_tag(line: &str) -> String {
    without_words(line, is_agent_word)
}

/// The intake tags, one row each: what is typed on an outbox or inbox line and what it does. The
/// outbox header, `notes outbox tags` and agent-web's outbox legend all print this table, so a
/// tag is added here once. A tag can go anywhere on the line, first included; a [`Look`] tag
/// leads the line or ends it.
pub const INTAKE_TAGS: &[(&str, &str)] = &[
    (
        "#p:<name>",
        "names the project; a name that matches none is left to the sweep's model",
    ),
    ("#agent", "files it on the agent board"),
    ("#plan", "plans it first, the plan held for your review"),
    ("#go", "no review: a plan runs as written"),
    ("#urgent #high #normal #low", "its priority"),
    (
        "#ask",
        "a quick read-only answer in today's notes inbox, no row",
    ),
    (
        "#investigate",
        "a longer read-only look, its findings in today's notes inbox, no row",
    ),
    (
        "<id>: <words>",
        "adds the words to that open row with no model, and closes a decide row",
    ),
];

/// What a line marked for a look asks for instead of a row: a quick answer (`#ask`) or a longer
/// read-only look (`#investigate`). Either is answered into today's notes inbox and files nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Ask,
    Investigate,
}

impl Look {
    pub const ALL: [Look; 2] = [Look::Ask, Look::Investigate];

    /// The tag's word without its `#`, as `notes outbox list --json` and the inbox capture name it.
    pub fn word(self) -> &'static str {
        match self {
            Look::Ask => "ask",
            Look::Investigate => "investigate",
        }
    }
}

fn look_word(w: &str) -> Option<Look> {
    let t = w.strip_prefix('#')?;
    Look::ALL
        .into_iter()
        .find(|l| t.eq_ignore_ascii_case(l.word()))
}

/// A word that says where a line goes, not what it says: `#p:`, `#agent`, `#plan`, `#go` or a
/// priority. A list heading's items each take these (`sheet::split_lists`).
pub fn is_routing_word(w: &str) -> bool {
    project_tag_word(w).is_some()
        || is_agent_word(w)
        || w.eq_ignore_ascii_case("#plan")
        || w.eq_ignore_ascii_case("#go")
        || (w.starts_with('#') && is_priority(w))
}

/// The look `line` is marked for, `#ask` or `#investigate`: the word is first or last, past any
/// bullet, checkbox and routing word, so `#p:nas #high #ask is it up?` asks. Only the text before
/// the marker comment counts.
pub fn look_tag(line: &str) -> Option<Look> {
    let head = line.find("<!--").map_or(line, |i| &line[..i]);
    let mut words = head.split_whitespace().skip_while(|w| {
        matches!(*w, "-" | "*" | "[" | "]")
            || (w.starts_with('[') && w.ends_with(']'))
            || is_routing_word(w)
    });
    let first = words.next().and_then(look_word);
    // The tag leads the question or ends it, so "document the #ask flow" stays a task.
    let last = head.split_whitespace().rev().find(|w| !is_routing_word(w));
    first.or_else(|| last.and_then(look_word))
}

/// `line` without its look tag and every routing word.
pub fn without_look_and_routing_tags(line: &str) -> String {
    without_words(line, |w| look_word(w).is_some() || is_routing_word(w))
}

fn without_words(line: &str, drop: impl Fn(&str) -> bool) -> String {
    // Only the dropped words and the space before each go; every other byte stays, so a line
    // with a double space or a tab is still found by its raw text after the move.
    let indent = &line[..line.len() - line.trim_start().len()];
    let mut out = indent.to_string();
    let mut rest = line.trim_start();
    let mut gap = "";
    while let Some(w) = rest.split_whitespace().next() {
        let after = &rest[w.len()..];
        if !drop(w) {
            if out.len() > indent.len() {
                out.push_str(gap);
            }
            out.push_str(w);
        }
        let ws = after.len() - after.trim_start().len();
        gap = &after[..ws];
        rest = &after[ws..];
    }
    out
}

/// Remove the first inline legacy `[YYYY-MM-DD]` due token, collapsing the surrounding
/// whitespace so no double space is left behind. No-op when the line has no token.
fn strip_due(line: &str) -> String {
    match find_due_span(line) {
        Some((open, close, _)) => {
            let head = line[..open].trim_end();
            let tail = line[close + 1..].trim_start();
            if tail.is_empty() {
                head.to_string()
            } else {
                format!("{head} {tail}")
            }
        }
        None => line.to_string(),
    }
}

/// Locate an inline `(every:…)` recurrence token: returns `(open, close, inner)` as
/// byte indices of the `(` and `)` plus the cadence text between `every:` and `)`.
/// Chosen deliberately in parens (not `[...]`) so it never collides with the `[date]`
/// due-token grammar. Only the first occurrence is returned.
fn find_every_span(line: &str) -> Option<(usize, usize, &str)> {
    let marker = "(every:";
    let open = line.find(marker)?;
    let inner_start = open + marker.len();
    let rel = line[inner_start..].find(')')?;
    let close = inner_start + rel;
    Some((open, close, &line[inner_start..close]))
}

/// Remove the first inline `(every:…)` token, collapsing surrounding whitespace so no
/// double space is left behind. No-op when the line has no token. Mirrors `strip_due`.
pub fn strip_every(line: &str) -> String {
    match find_every_span(line) {
        Some((open, close, _)) => {
            let head = line[..open].trim_end();
            let tail = line[close + 1..].trim_start();
            if tail.is_empty() {
                head.to_string()
            } else {
                format!("{head} {tail}")
            }
        }
        None => line.to_string(),
    }
}

/// Map a weekday term (`mon`…`sun`, or a longer form like `monday`) to a `Weekday`.
/// Matches on the first three letters so both `fri` and `friday` resolve. Terms are
/// assumed ASCII (cadence tokens always are), so the byte slice is safe.
fn weekday_from(term: &str) -> Option<Weekday> {
    let key = if term.len() >= 3 { &term[..3] } else { term };
    Some(match key {
        "mon" => Weekday::Mon,
        "tue" => Weekday::Tue,
        "wed" => Weekday::Wed,
        "thu" => Weekday::Thu,
        "fri" => Weekday::Fri,
        "sat" => Weekday::Sat,
        "sun" => Weekday::Sun,
        _ => return None,
    })
}

/// Does a single cadence term fire on `date`? Understands: `day` (always), `weekday`
/// (Mon–Fri), `weekend` (Sat/Sun), weekday names (`fri`, `friday`), `last` (last day
/// of the month), and day-of-month (`1st`, `15th`, or a bare `15`). Unknown → false.
fn term_matches(term: &str, date: NaiveDate) -> bool {
    let t = term.trim().to_lowercase();
    match t.as_str() {
        "" => false,
        "day" | "daily" => true,
        "weekday" => !matches!(date.weekday(), Weekday::Sat | Weekday::Sun),
        "weekend" => matches!(date.weekday(), Weekday::Sat | Weekday::Sun),
        // last day of the month: tomorrow rolls into a new month.
        "last" => (date + Duration::days(1)).month() != date.month(),
        _ => {
            if let Some(wd) = weekday_from(&t) {
                return date.weekday() == wd;
            }
            // Day-of-month: leading digits of `1st` / `15th` / bare `15`.
            let digits: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
            match digits.parse::<u32>() {
                Ok(n) => date.day() == n,
                Err(_) => false,
            }
        }
    }
}

/// True when the line carries an `(every:…)` token whose cadence fires on `date`.
/// Comma-separated terms are OR'd (`every:mon,thu`). No token → false.
pub fn recurs_on(line: &str, date: NaiveDate) -> bool {
    match find_every_span(line) {
        Some((_, _, inner)) => inner.split(',').any(|term| term_matches(term, date)),
        None => false,
    }
}

/// `s` as a YAML double-quoted scalar, quotes included. A JSON string is one, so no title can
/// end the value early or break the front matter; `unquote_yaml` reads it back.
pub fn yaml_quote(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_default()
}

/// The value of one front-matter scalar: a double-quoted one has its escapes decoded (what
/// `yaml_quote` writes: `\\`, `\"`, `\n`, `\t`, `\uXXXX`), a single-quoted one only its quotes
/// stripped, a bare one is returned as is. The caller trims first.
pub fn unquote_yaml(v: &str) -> String {
    if let Some(inner) = v.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        let mut out = String::with_capacity(inner.len());
        let mut it = inner.chars();
        while let Some(c) = it.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match it.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('b') => out.push('\u{8}'),
                Some('f') => out.push('\u{c}'),
                Some('0') => out.push('\0'),
                Some('/') => out.push('/'),
                Some('u') => {
                    let hex: String = it.by_ref().take(4).collect();
                    match u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                        Some(ch) => out.push(ch),
                        None => {
                            out.push_str("\\u");
                            out.push_str(&hex);
                        }
                    }
                }
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        }
        return out;
    }
    v.strip_prefix('\'')
        .and_then(|s| s.strip_suffix('\''))
        .unwrap_or(v)
        .to_string()
}

/// Pull a top-level scalar `key: value` out of flat YAML text (e.g. a Sentinel watch
/// manifest) without pulling in a YAML crate. Returns the value with surrounding single
/// or double quotes stripped and whitespace trimmed. First match wins; comment lines
/// (`# …`) and non-matching keys are skipped. `None` if the key is absent or empty.
///
/// Block scalars (`key: >-` / `|-` / `>` / `|` / `>+` / `|+`) are read: the indented
/// block beneath the marker is collected and folded to ONE line, whatever the style.
/// Folding a literal `|` block is not what YAML says, and is deliberate — every caller
/// here renders a single line of a note, so a value with newlines in it would break the
/// markdown rather than inform it.
///
/// This case is the whole reason this function has a history. It used to return the
/// marker verbatim, so the daily note's `## Watches` section read
/// `- TRIP deploy-drift - >- (command, 6h)` for every manifest whose description was a
/// block — which was most of them, since a long description is exactly when you reach
/// for `>-`. That is the third hand-rolled YAML reader in this system to be caught
/// mangling block scalars (the other two were in watch-companion-loop and are now a
/// python parser); the failure is always silent, because a marker is a valid string.
pub fn parse_yaml_scalar(text: &str, key: &str) -> Option<String> {
    let prefix = format!("{key}:");
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let t = line.trim_start();
        if t.starts_with('#') {
            continue;
        }
        let Some(rest) = t.strip_prefix(&prefix) else {
            continue;
        };
        let v = rest.trim();
        if is_block_marker(v) {
            return fold_block(&mut lines);
        }
        let v = unquote_yaml(v);
        let v = v.trim();
        if v.is_empty() {
            return None;
        }
        return Some(v.to_string());
    }
    None
}

/// Is this value a YAML block-scalar indicator rather than a value? Covers both styles
/// (`>` folded, `|` literal) with every chomping modifier, plus an explicit indent digit
/// (`>-2`). Anything else — including a value that merely starts with `>` — is a scalar.
fn is_block_marker(v: &str) -> bool {
    let mut c = v.chars();
    if !matches!(c.next(), Some('>') | Some('|')) {
        return false;
    }
    c.all(|ch| matches!(ch, '-' | '+') || ch.is_ascii_digit())
}

/// Collect the indented block under a block-scalar marker and fold it to one line.
/// Stops at the first line that is neither blank nor indented — i.e. the next key.
fn fold_block<'a, I: Iterator<Item = &'a str>>(lines: &mut I) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    for line in lines {
        if line.trim().is_empty() {
            // A blank line inside a folded block is a paragraph break. The daily note
            // wants one line, so it collapses to a single space like any other gap.
            continue;
        }
        if !line.starts_with(' ') && !line.starts_with('\t') {
            break; // dedent: the block ended and this is the next key
        }
        parts.push(line.trim().to_string());
    }
    let joined = parts.join(" ");
    let joined = joined.trim();
    (!joined.is_empty()).then(|| joined.to_string())
}

/// Strip a trailing ` (Nd)` day-count suffix, if any.
fn strip_trailing_day(s: &str) -> String {
    let t = s.trim_end();
    if let Some(p) = t.rfind(" (") {
        let inner = &t[p + 2..];
        if let Some(num) = inner.strip_suffix("d)") {
            if !num.is_empty() && num.chars().all(|c| c.is_ascii_digit()) {
                return t[..p].to_string();
            }
        }
    }
    t.to_string()
}

#[cfg(test)]
mod tests;
