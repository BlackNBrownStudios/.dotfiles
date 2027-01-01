//! The stamped rows an add, a filing, a split or a standing epic writes.

use super::*;

/// The rows [`new_rows`] stamps: one per text, all with the same version, marker and details.
pub(super) struct NewRows<'a> {
    pub texts: &'a [String],
    /// The version each row is tagged for.
    pub to: Option<V>,
    /// The project's open version.
    pub cur: Option<V>,
    /// Tokens added to each row's marker.
    pub marker: &'a [String],
    pub details: &'a [String],
}

impl<'a> NewRows<'a> {
    /// `texts` alone: no version tag, marker or details.
    pub fn of(texts: &'a [String], cur: Option<V>) -> Self {
        NewRows {
            texts,
            to: None,
            cur,
            marker: &[],
            details: &[],
        }
    }
}

/// The stamped rows for `texts` on `name`'s board, each followed by `details`: created tag,
/// default priority, the `to` tag, `marker` tokens and an id per row when the registry gives
/// the project a `code`. The ids run consecutively from [`next_id`], so rows written in one
/// call never share one. A row naming a closed parent, in this project or another, goes under
/// the open row above it, or off it ([`crate::epics::Parents`]), saying so on stderr.
pub(super) fn new_rows(
    p: &Profile,
    name: &str,
    proj_dir: &Path,
    rows: &NewRows,
) -> Result<Vec<String>> {
    let &NewRows {
        texts,
        to,
        cur,
        marker,
        details,
    } = rows;
    let today = chrono::Local::now().date_naive();
    let code = project_map::Registry::load().and_then(|r| r.code(name));
    if code.is_none() {
        eprintln!(
            "(no id: '{name}' has no `code` in project-map.json trackers; the row is unaddressable by id)"
        );
    }
    if code.is_none() && texts.iter().any(|t| crate::epics::is_epic(t)) {
        bail!(
            "'{name}' has no `code` in project-map.json trackers, so an epic would get no id \
             for its stories' #of/<id> to name"
        );
    }
    let first = code.as_ref().map(|c| next_id_n(proj_dir, c));
    // One read of the tree for every parent the rows name, not one per row.
    let parents: Vec<String> = texts
        .iter()
        .filter_map(|t| crate::epics::parent_of(t))
        .collect();
    let ix = (!parents.is_empty()).then(|| crate::epics::Parents::of(p, proj_dir, &parents));
    let mut block = Vec::new();
    for (k, text) in texts.iter().enumerate() {
        let typed = md::one_priority(&format!("- [ ] {}", row_words(text)?));
        let typed = crate::reasons::priced(&typed)?;
        crate::reasons::refuse_bad("", &typed)?;
        crate::split_phase::refuse_row_text(&typed)?;
        projects::refuse_retired_tag("", &typed)?;
        let typed = relinked_row(&ix, typed);
        let mut line = md::stamp_line(&typed, today, today);
        if let Some(v) = to {
            line = project_sweep::retag(&line, v, Some(v) == cur).0;
        }
        if let (Some(code), Some(n)) = (&code, first) {
            line = md::add_marker(&line, &format!("id:{code}-{}", n + k as u64));
        }
        for m in marker {
            line = md::add_marker(&line, m);
        }
        block.push(line);
        block.extend(md::brief_lines("", details));
    }
    Ok(block)
}

/// `row` off a closed `#of/` parent by [`crate::epics::Parents::relink`], saying so on stderr.
fn relinked_row(ix: &Option<crate::epics::Parents>, row: String) -> String {
    let moved = ix
        .as_ref()
        .zip(crate::epics::parent_of(&row))
        .and_then(|(ix, q)| ix.relink(&q));
    let Some(moved) = moved else { return row };
    eprintln!("  {}", moved.why());
    moved.apply(&row)
}
