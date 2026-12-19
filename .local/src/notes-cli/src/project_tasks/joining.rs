//! The open row a filing joins instead of writing rows: the one `--dup` names, the one with the
//! line's cause, or the one every text of a model-written filing twins; and the `--dup` write.

use super::*;

/// The row a filing joins instead of writing rows: the one `--dup` names, else the open row of
/// `base` with the line's cause ([`cause_twin`], whatever either title says), else the open row
/// a model-written filing (not as written, not a standing link's rows) twins.
pub(super) fn dup_target(
    how: &How,
    as_is: bool,
    linked: bool,
    base: &str,
    line: &sheet::InboxLine,
) -> Option<String> {
    match how {
        How::Dup(id) => Some(id.clone()),
        How::Rows { texts, .. } if !linked => caused_row(base, line).or_else(|| {
            // A row keyed by another cause is another fault, however alike its title.
            let base = match Cause::of(&line.raw) {
                Some(c) => std::borrow::Cow::Owned(other_causes_out(base, &c)),
                None => std::borrow::Cow::Borrowed(base),
            };
            (!as_is).then(|| joined_twin(&base, texts, line)).flatten()
        }),
        _ => None,
    }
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
