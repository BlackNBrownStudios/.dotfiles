//! The open row a filing joins instead of writing rows: the one `--dup` names, the one with the
//! line's cause, the one every text of a model-written filing twins, or the open fault row of the
//! same parent a session's follow-up repeats; and the `--dup` write.

use super::*;

/// The row a filing joins instead of writing rows: the one `--dup` names, else the open row of
/// `base` with the line's cause ([`cause_twin`], whatever either title says), else the open row
/// a model-written filing (not as written, not a standing link's rows) twins, else the open fault
/// row a session's follow-up repeats ([`fault_fold`]). `linked` is the rows a standing link
/// rewrote, on the second pass: only they carry the `#of/` parent the fold matches by. `own` is the
/// rows the line's own session works ([`crate::gate::rows_worked`]): no twin or fold may name one,
/// since it closes with the follow-up inside (hc-2366), unless the line repeats its very words.
pub(super) fn dup_target(
    how: &How,
    as_is: bool,
    linked: Option<&[String]>,
    base: &str,
    line: &sheet::InboxLine,
    own: &[String],
) -> Option<String> {
    let texts = match how {
        How::Dup(id) => return Some(id.clone()),
        How::Rows { texts, .. } => texts,
    };
    let others = own_rows_shut(base, own, texts);
    let twin = || {
        caused_row(base, line).or_else(|| {
            let base = others.as_str();
            // A row keyed by another cause is another fault, however alike its title.
            let base = match Cause::of(&line.raw) {
                Some(c) => std::borrow::Cow::Owned(other_causes_out(base, &c)),
                None => std::borrow::Cow::Borrowed(base),
            };
            (!as_is).then(|| joined_twin(&base, texts, line)).flatten()
        })
    };
    // A line filed as written joins with no `was:` line, so a fold would drop its words.
    let rows = linked.unwrap_or(texts);
    linked
        .is_none()
        .then(twin)
        .flatten()
        .or_else(|| (!as_is).then(|| fault_fold(&others, rows, line)).flatten())
}

/// `base` with the open rows `own` marked done, so each keeps its detail lines and no open-row check
/// names it; one whose words, tags aside, are a text of `texts` stays open, as a line sent again.
fn own_rows_shut(base: &str, own: &[String], texts: &[String]) -> String {
    let words = |t: &str| crate::propose::bare_words(t).to_lowercase();
    let said: Vec<String> = texts.iter().map(|t| words(t)).collect();
    let shut = |l: &str| {
        md::is_open_task(l)
            && md::row_id(l).is_some_and(|id| own.iter().any(|o| o.eq_ignore_ascii_case(&id)))
            && !said.contains(&words(&md::task_text(l)))
    };
    base.split_inclusive('\n')
        .map(|l| match l.trim_end_matches('\n') {
            row if shut(row) => l.replacen("[ ]", "[x]", 1).replacen("[/]", "[x]", 1),
            _ => l.to_string(),
        })
        .collect()
}

/// The least [`closest_where`] percent at which a session's follow-up folds into an open fault
/// row of its parent. measured: on the agent-runtime board of 2026-12-28 (155 session `was:` lines
/// scored against the other open rows of their parent), the ar-11414 trio scored 55 and 44, every
/// fix pair at 35 or more was one fault worded twice (ar-11411/ar-11357 50, ar-11257/ar-11256 41,
/// ar-11225/ar-11253 38), and the next fix pair below scored 34 on two faults (ar-11519/ar-11535).
pub(super) const FOLD_MIN: usize = 35; // mechanism: the measured line between one fault worded twice and two faults, no operator choice

/// The open row a session's follow-up `line` folds into instead of filing `rows`: when it files
/// one fault row (`fix(...)`, or `#why/fault` or `#why/runtime-fault`) under an `#of/` parent,
/// the open fault row of that parent whose words are [`closest_where`] it at [`FOLD_MIN`] or more
/// and that names one of the files or code names the line does ([`code_names`]). Triage filed one
/// fault three times in three wordings (ar-11414/ar-11416/ar-11419, 2026-12-22): a title twin
/// ([`near_twin`]) is too strict for that, and the line's paragraph is what repeats. A line with
/// a cause is a writer's own (ar-11672 dedupes those); a line from no session item, or naming no
/// file, never folds; nor does a row of the line's own session ([`sibling`]).
pub(super) fn fault_fold(base: &str, rows: &[String], line: &sheet::InboxLine) -> Option<String> {
    let [row] = rows else {
        return None;
    };
    let row = format!("- [ ] {row}");
    if origin_item(&line.text).is_none() || Cause::of(&line.raw).is_some() || !is_fault(&row) {
        return None;
    }
    let parent = crate::epics::parent_of(&row)?;
    let names = code_names(&line.text);
    if names.is_empty() {
        return None;
    }
    let keep = |lines: &[&str], i: usize| {
        let l = lines[i];
        crate::epics::parent_of(l).as_deref() == Some(parent.as_str())
            && is_fault(l)
            && std::iter::once(l.to_string())
                .chain(md::row_details(lines, i))
                .any(|t| !code_names(&t).is_disjoint(&names))
    };
    closest_where(base, &line.text, 1, FOLD_MIN, keep)
        .first()
        .and_then(|(_, l)| md::row_id(l))
}

/// Is the row line `line` a fault: a `fix(...)` row, or one tagged `#why/fault` or
/// `#why/runtime-fault`.
fn is_fault(line: &str) -> bool {
    crate::md::row_type_area(line).is_some_and(|(t, _)| t == "fix")
        || md::find_hashtags(line)
            .iter()
            .any(|t| t == "why/fault" || t == "why/runtime-fault")
}

/// The files and code names `text` names, lower-cased: a word led by a letter, 4 or more long,
/// that is an identifier (`_` or `::` inside: `cmd_reload's`, `agent_core::caller`), a file with
/// an extension (`queue.rs`) or a path of three or more parts (`.local/bin/agentctl:1336`),
/// trimmed of edge punctuation, a `'s` and a `:<line>`, and such a path's last part too. A prose
/// pair (`read/write`, `and/or`) is no name, so two faults are not one by sharing it.
/// Tags and the marker are out.
pub(super) fn code_names(text: &str) -> Words {
    let lead =
        |w: &str| w.chars().count() >= 4 && w.chars().next().is_some_and(char::is_alphabetic);
    let file = |w: &str| {
        w.rsplit_once('.').is_some_and(|(stem, ext)| {
            stem.len() >= 2
                && (1..=4).contains(&ext.len())
                && ext.starts_with(|c: char| c.is_ascii_alphabetic())
                && ext.chars().all(|c| c.is_ascii_alphanumeric())
        })
    };
    let mut out = Words::new();
    for w in crate::propose::bare_words(text).split_whitespace() {
        let w = w.trim_matches(|c: char| !(c.is_alphanumeric() || c == '_'));
        let w = w.strip_suffix("'s").unwrap_or(w).to_lowercase();
        let w = match w.rsplit_once(':') {
            Some((head, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => head,
            _ => &w,
        };
        let path = w.matches('/').count() >= 2 || (w.contains('/') && file(w));
        if lead(w) && (w.contains('_') || w.contains("::") || file(w) || path) {
            out.insert(w.to_string());
        }
        if let Some((_, last)) = w.rsplit_once('/').filter(|_| path) {
            if lead(last) {
                out.insert(last.to_string());
            }
        }
    }
    out
}

/// The open row every text of a model-written filing twins ([`twin_id`]), when it is one and the
/// same row: a mixed line files as the model wrote it, so no row's words are dropped with no row
/// to hold them. A sibling of the inbox `line`'s own `#from/` item is no twin.
pub(super) fn joined_twin(base: &str, texts: &[String], line: &sheet::InboxLine) -> Option<String> {
    let twins: Vec<Option<String>> = texts
        .iter()
        .map(|t| twin_id(base, &md::without_agent_tag(t), Some(&line.text)))
        .collect();
    twins
        .first()
        .cloned()
        .flatten()
        .filter(|first| twins.iter().all(|t| t.as_deref() == Some(first.as_str())))
}

/// `base` with `details` added under the open row `id` (the `--dup` write), and those detail
/// lines as written. Refuses a bad id or a row that is not open on `dest`, before any write.
pub(super) fn join_row(
    base: &str,
    dest: &Path,
    id: &str,
    details: &[String],
) -> Result<(String, Vec<String>)> {
    if !md::is_row_id(id) {
        bail!("--dup takes the id of an open row (like ar-142), not '{id}'");
    }
    let hit = Pick::Id(id.to_string());
    let from = sheet::section_of(base, |l| hit.hits(l));
    let Some(new) = md::append_details(base, from, |l| hit.hits(l), details) else {
        bail!(
            "no open row {id} on {}, so nothing was filed",
            dest.display()
        );
    };
    Ok((new, details.iter().map(|d| format!("  {d}")).collect()))
}
