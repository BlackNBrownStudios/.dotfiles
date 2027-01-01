//! Rows found by id in every profile, and whether a row's work can still close done: the rows
//! `notes board --json --id` prints, and the check `ptask drop --dup` makes of its target (ar-5747).

use super::{rows_where, with_id, FeedRow};
use crate::config::{self, Profile};
use crate::daily;
use anyhow::{bail, Result};
use chrono::Local;

/// The rows whose line `wanted` picks wherever they sit, in every profile in board order ([`rows_where`]).
pub(super) fn every_row_where(
    wanted: &dyn Fn(&str) -> bool,
    today: chrono::NaiveDate,
) -> Result<Vec<FeedRow>> {
    let mut rows = Vec::new();
    let layout = config::board_layout().unwrap_or_default();
    for name in layout.sort(config::all_profile_names()?) {
        let Ok(p) = config::resolve(Some(&name)) else {
            continue;
        };
        rows.extend(profile_rows(&p, wanted, today));
    }
    Ok(rows)
}

/// The rows of one profile whose line `wanted` picks ([`rows_where`]), project by project.
fn profile_rows(
    p: &Profile,
    wanted: &dyn Fn(&str) -> bool,
    today: chrono::NaiveDate,
) -> Vec<FeedRow> {
    let automation = config::automation(&p.name);
    let mut rows = Vec::new();
    for (proj, summary) in daily::discover_project_dirs(p) {
        let Some(dir) = summary.parent() else {
            continue;
        };
        for mut r in rows_where(&p.name, &proj, dir, today, wanted) {
            r.automation = automation;
            rows.push(r);
        }
    }
    rows
}

/// The most dup closes [`dead_work`] follows, as `agent-queue gate` does (fleet crate board.rs DUP_HOPS).
const DUP_HOPS: usize = 4;

/// Why the work of row `id` can never close done, as `agent-queue gate` reads an `#after/<id>`
/// dead: the row, followed through each dup close to the row it was folded into, was dropped, no
/// row has the id, or the chain is longer than [`DUP_HOPS`]. `None` when it is open anywhere or
/// closed done. Each id is looked for in `p` first, then in every profile (a row id is unique
/// across them). Why: on 2026-11-29 a cleanup dup-closed 120 sheet copies into their own dropped
/// agent rows, and the rows gated on the copies waited for good (ar-5747).
fn dead_work(p: &Profile, id: &str) -> Result<Option<String>> {
    let today = Local::now().date_naive();
    let first = id.trim().to_lowercase();
    let mut id = first.clone();
    let mut via = String::new();
    for _ in 0..=DUP_HOPS {
        let ids = std::slice::from_ref(&id);
        let mut rows = profile_rows(p, &with_id(ids), today);
        if rows.is_empty() {
            rows = every_row_where(&with_id(ids), today)?;
        }
        let dead = match row_work(&rows) {
            Work::Kept => return Ok(None),
            Work::Dropped => "was dropped, and its work never delivered",
            Work::Missing => "has no row",
            Work::Dup(d) => {
                via.push_str(&format!(" (folded into {d})"));
                id = d;
                continue;
            }
        };
        return Ok(Some(match via.is_empty() {
            true => format!("{first} {dead}"),
            false => format!("{first}{via}: {id} {dead}"),
        }));
    }
    Ok(Some(format!(
        "{first}{via} is folded more than {DUP_HOPS} times"
    )))
}

/// What one id's rows say of its work, read as `agent-queue gate` reads them (fleet crate board.rs rows_state).
enum Work {
    Kept,
    Dropped,
    Missing,
    Dup(String),
}

/// Each row is open (open or doing), else dropped by its `dropped:` stamp, else a dup, else done;
/// the id is kept when any row is open or done, else the first dup, else dropped. No rows: missing.
fn row_work(rows: &[FeedRow]) -> Work {
    if rows.is_empty() {
        return Work::Missing;
    }
    let mut dup = None;
    for r in rows {
        let dropped = r
            .wire
            .marker
            .as_deref()
            .is_some_and(|m| m.split_whitespace().any(|t| t == "dropped:"));
        match (r.wire.state.as_str(), dropped, &r.wire.dup) {
            ("open" | "doing", _, _) | (_, false, None) => return Work::Kept,
            (_, false, Some(d)) => dup = dup.or_else(|| Some(d.to_lowercase())),
            (_, true, _) => {}
        }
    }
    dup.map_or(Work::Dropped, Work::Dup)
}

/// `drop`'s stamp ([`crate::project_tasks::drop_stamp`]), once a `--dup` target passes
/// [`refuse_dup_into_dead_work`].
pub(crate) fn drop_stamp(p: &Profile, why: Option<&str>, dup: Option<&str>) -> Result<String> {
    let stamp = crate::project_tasks::drop_stamp(why, dup)?;
    refuse_dup_into_dead_work(p, dup)?;
    Ok(stamp)
}

/// Refuse `drop --dup <d>` when `d`'s work can never close done ([`dead_work`]): `d`
/// was dropped, folded on into a dropped row, or names no row. A dup says this row's work lives on
/// in `d`, so one into dead work closes it as if delivered, and names none of the rows gated on it.
/// Why: on 2026-11-29 a cleanup read `notes board --json`'s `state: done` on 119 dropped agent rows
/// as finished and closed the open human-sheet copy each one's needs-person work had moved to as
/// its dup, and the rows gated on those copies were left on gates that never clear (ar-5747).
fn refuse_dup_into_dead_work(p: &Profile, dup: Option<&str>) -> Result<()> {
    let Some(d) = dup else {
        return Ok(());
    };
    if let Some(dead) = dead_work(p, d)? {
        bail!(
            "{dead}, so a dup of it would close this row's work undelivered: if that work is \
             gone, drop it with --why \"<why>\" (which frees the rows waiting on it); if it moved, \
             --dup the row it moved to"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_sheet::Lane;
    use crate::project_tasks::inbox_tests::{row_of, vault};
    use crate::project_tasks::{drop, Pick};

    // ar-5747: a chain of dup closes longer than `agent-queue gate` follows reads dead there, so a
    // dup into its far end is refused; one hop shorter is followed to the open row and closes.
    #[test]
    fn a_dup_past_the_gates_hop_limit_is_refused() {
        let sheet: String = (1..=7)
            .map(|n| format!("- [ ] feat(ui): the menu, copy {n} #high <!-- id:hc-{n} -->\n"))
            .collect();
        let v = vault("dup-hops", "", &sheet);
        let close = |id: &str, dup: &str| {
            let pick = Pick::Id(id.into());
            drop(
                &v.p,
                &v.log,
                "scratch",
                &pick,
                None,
                Some(dup),
                Lane::Human,
                None,
            )
        };
        for n in (2..=5).rev() {
            assert_eq!(
                close(&format!("hc-{n}"), &format!("hc-{}", n + 1)).unwrap(),
                0
            );
        }
        // hc-2 -> hc-6 is four hops to the open row: the gate reads it, so the dup closes
        assert_eq!(close("hc-1", "hc-2").unwrap(), 0);
        // hc-1 -> hc-6 is five
        let err = close("hc-7", "hc-1").unwrap_err().to_string();
        assert!(err.contains("folded more than 4 times"), "{err}");
    }

    // ar-5747: a dup into a dropped row is refused and writes nothing, since it would close the
    // row's work as if delivered (2026-11-29: 119 sheet copies dup-closed into their own dropped
    // agent rows). The target is followed as `agent-queue gate` follows it.
    #[test]
    fn a_dup_into_a_dropped_row_is_refused_and_one_into_a_kept_row_closes() {
        let v = vault(
            "dup-dropped",
            "",
            "- [ ] feat(ui): the menu #high <!-- id:sc-1 -->\n\
             - [ ] feat(ui): the menu, a sheet copy #high <!-- id:sc-2 -->\n\
             - [ ] feat(ui): the map #high <!-- id:sc-3 -->\n\
             - [ ] feat(ui): the map, a sheet copy #high <!-- id:sc-4 -->\n\
             - [ ] feat(ui): the map, a second copy #high <!-- id:sc-5 -->\n",
        );
        let close = |id: &str, why: Option<&str>, dup: Option<&str>| {
            let pick = Pick::Id(id.into());
            drop(&v.p, &v.log, "scratch", &pick, why, dup, Lane::Human, None)
        };
        assert_eq!(close("sc-1", Some("stale"), None).unwrap(), 0);
        let err = close("sc-2", None, Some("sc-1")).unwrap_err().to_string();
        assert!(
            err.contains("sc-1 was dropped") && err.contains("--why"),
            "{err}"
        );
        assert!(
            row_of(&v, "sc-2").starts_with("- [ ]"),
            "a refusal writes nothing"
        );
        let err = close("sc-2", None, Some("sc-9")).unwrap_err().to_string();
        assert!(err.contains("sc-9 has no row"), "{err}");
        // negative control: a dup into an open row closes, and the row folded into it keeps its work
        assert_eq!(close("sc-4", None, Some("sc-3")).unwrap(), 0);
        assert!(row_of(&v, "sc-4").contains("dup:sc-3"));
        assert_eq!(dead_work(&v.p, "sc-4").unwrap(), None);
        // once sc-3 is dropped, a row folded into it has dead work too, and a dup of it is refused
        assert_eq!(close("sc-3", Some("stale"), None).unwrap(), 0);
        let err = close("sc-5", None, Some("sc-4")).unwrap_err().to_string();
        assert!(
            err.contains("sc-4 (folded into sc-3): sc-3 was dropped"),
            "{err}"
        );
    }
}
