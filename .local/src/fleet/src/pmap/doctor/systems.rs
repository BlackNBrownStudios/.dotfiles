//! The check over each tracker's systems list.

use super::*;

/// Check 4e: the systems list of every tracker builds, by the code `project-stage-check --list` runs.
/// One that does not leaves the project's rows with no area to pick, seen only when a caller asks for
/// the list (ar-13169). A SYSTEMS_DOC that cannot be read is a FAIL, so a CI run cannot skip this.
pub(super) fn systems(c: &Ctx, r: &mut Report) {
    let doc = crate::stage_check::systems_doc();
    if std::fs::read_to_string(&doc).is_err() {
        let m = format!("no systems doc at {doc}; cannot check the systems lists");
        return match fleet_base::env_set("SYSTEMS_DOC") {
            Some(_) => r.fail(m),
            None => r.skip(m),
        };
    }
    let all: Vec<&str> = c.trackers().map(|(k, _)| k).collect();
    let bad: Vec<String> = all
        .iter()
        .filter_map(|k| {
            let e = crate::stage_check::systems_build(&c.map, &c.reg, &doc, k).err()?;
            Some(format!("trackers.{k}: the systems list did not build: {e}"))
        })
        .collect();
    if r.fails(bad) == 0 {
        count_line(
            r,
            all.len(),
            "all {} systems lists build",
            "no trackers to build a systems list for",
        );
    }
}
