//! The unit check of red-close-check: an item for triage's fix(unit) row (item_unit, `fix(unit): <unit> failed...`)
//! closes ok only once systemctl no longer lists its unit as failed, merged: and proves_at: or not, since the cause
//! check alone let one close while the unit still read failed (ar-13034). agent-land's watch-gate refuses on it too.
//! The list is the one reader fleet-bench's triage reads too (failed_units.rs); one that cannot be read is said on
//! stderr and lets the close through, as an unread cause list does.

use super::{Progs, Red, Said, EX_WATCH_OPEN};

/// The unit check: an item for a failed unit is refused while systemctl still lists the unit as failed.
pub(super) fn check(i: &Red, p: &dyn Progs, said: &mut Vec<String>) -> i32 {
    let Some(u) = item_unit(&i.title) else {
        return 0;
    };
    match held(p, u) {
        Ok(None) => 0,
        Err(why) => {
            said.push(format!("agent-queue: {why}"));
            0
        }
        Ok(Some(why)) => {
            let slug = i.slug;
            said.push(format!("agent-queue: {slug} is the fix of failed unit {u}, and done ok would say that red is gone: {why}. Start it again once its fix is live (systemctl --user start {u}) and close it once it no longer reads failed, or leave it in review (agent-queue move {slug} review) until then"));
            // gate: aq-unit-close
            EX_WATCH_OPEN
        }
    }
}

/// watch_gate's unit check: the refusal while systemctl lists the item's unit as failed; a list that cannot be read is a
/// note in `said`, and the landing goes on.
pub(super) fn gate(title: &str, p: &dyn Progs, said: &mut Vec<Said>) -> Option<String> {
    match held(p, item_unit(title)?) {
        Ok(why) => why,
        Err(why) => {
            said.push(Said::Err(format!("agent-land: {why}")));
            None
        }
    }
}

/// item_unit: the unit of an item for triage's fix(unit) row, whose title is `fix(unit): <unit> failed...`
/// (bench/triage.rs unit_rows), else none. The title alone says so: a row promoted from the board carries no `red`
/// tag, and one closed ok unchecked for it (ar-13044, ar-13566).
fn item_unit(title: &str) -> Option<&str> {
    title.strip_prefix("fix(unit): ")?.split_whitespace().next()
}

/// held: why the close of unit `u`'s red is held while systemctl lists `u` as failed, Ok(None) once it does not,
/// Err the note when the list cannot be read (the close goes on).
fn held(p: &dyn Progs, u: &str) -> Result<Option<String>, String> {
    let list = p.failed_units().ok_or_else(|| {
        format!("unit {u} not checked (systemctl --user cannot list the failed units)")
    })?;
    Ok(fleet_base::failed_units::result_of(&list, u)
        .map(|res| format!("systemctl --user still lists unit {u} as failed ({res})")))
}

#[cfg(test)]
mod tests {
    use super::super::tests::{fake, gate, no_file, red};
    use super::super::{check, Red, Said, EX_WATCH_OPEN};

    const UNIT: &str = "fix(unit): git-sync-notes.service failed: exit-code";
    const FAILED: &str =
        "other.timer\tdone\tloaded\tno\ngit-sync-notes.service\texit-code\tloaded\tno\n";

    #[test]
    fn a_unit_red_closes_only_once_its_unit_is_not_failed() {
        // ar-13034: merged, so the cause check passes; the unit still failed refuses.
        let item = Red {
            merged: "abc".into(),
            ..red("red cause:c9", UNIT)
        };
        let failed = fake(&[], &[("failed-units", 0, FAILED)]);
        let (rc, said) = check(&item, &failed, &no_file());
        assert_eq!(rc, EX_WATCH_OPEN);
        assert!(
            said[0].starts_with("agent-queue: fix-w is the fix of failed unit git-sync-notes.service, and done ok would say that red is gone: systemctl --user still lists unit git-sync-notes.service as failed (exit-code)."),
            "{said:?}"
        );
        // ar-13566: one promoted from the board, with no red tag, is refused the same.
        let untagged = red("cleanup tier3", UNIT);
        assert_eq!(check(&untagged, &failed, &no_file()), (rc, said));
        // The same item closes once the unit is off the list.
        let cleared = fake(
            &[],
            &[("failed-units", 0, "other.timer\tdone\tloaded\tno\n")],
        );
        assert_eq!(check(&item, &cleared, &no_file()), (0, vec![]));
        // A list that cannot be read is said and lets the close through.
        let unread = fake(&[], &[("failed-units", 1, "")]);
        assert_eq!(
            check(&item, &unread, &no_file()),
            (0, vec!["agent-queue: unit git-sync-notes.service not checked (systemctl --user cannot list the failed units)".to_string()])
        );
        // NEGATIVE CONTROL: a red of another kind, or a fix that only names the unit, never reads the list.
        let quiet = fake(&[], &[("failed-units", 0, FAILED)]);
        assert_eq!(
            check(
                &red("cleanup", "fix(notes): git-sync-notes.service failed"),
                &quiet,
                &no_file()
            ),
            (0, vec![])
        );
        let runner = Red {
            merged: "abc".into(),
            ..red("red cause:c9", "fix(runner): git-sync-notes is STALLED")
        };
        assert_eq!(check(&runner, &quiet, &no_file()), (0, vec![]));
        assert!(quiet.calls.borrow().is_empty());
    }

    #[test]
    fn the_watch_gate_refuses_a_unit_red_while_its_unit_is_failed() {
        let failed = fake(&[], &[("failed-units", 0, FAILED)]);
        let (why, _) = gate("red", UNIT, "o/r#42", &failed);
        assert_eq!(
            why.as_deref(),
            Some("systemctl --user still lists unit git-sync-notes.service as failed (exit-code)")
        );
        assert_eq!(gate("cleanup tier3", UNIT, "o/r#42", &failed).0, why);
        let cleared = fake(&[], &[("failed-units", 0, "")]);
        assert_eq!(gate("red", UNIT, "o/r#42", &cleared), (None, vec![]));
        let unread = fake(&[], &[("failed-units", 1, "")]);
        assert_eq!(
            gate("red", UNIT, "o/r#42", &unread),
            (None, vec![Said::Err("agent-land: unit git-sync-notes.service not checked (systemctl --user cannot list the failed units)".into())])
        );
    }
}
