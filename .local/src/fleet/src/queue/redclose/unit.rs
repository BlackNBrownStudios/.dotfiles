//! The unit check of red-close-check: a red item for triage's fix(unit) row (item_unit, `fix(unit): <unit> failed...`)
//! closes ok only once systemctl no longer lists its unit as failed, merged: and proves_at: or not, since the cause
//! check alone let one close while the unit still read failed (ar-13034). agent-land's watch-gate refuses on it too.
//! The list is the one reader fleet-bench's triage reads too (failed_units.rs); one that cannot be read is said on
//! stderr and lets the close through, as an unread cause list does.

use super::{has_word, Progs, Red, Said, EX_WATCH_OPEN};

/// The unit check: a red item for a failed unit is refused while systemctl still lists the unit as failed.
pub(super) fn check(i: &Red, p: &dyn Progs, said: &mut Vec<String>) -> i32 {
    let Some(u) = item_unit(&i.tags, &i.title) else {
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
            said.push(format!("agent-queue: {slug} is a red item for unit {u}, and done ok would say that red is gone: {why}. Start it again once its fix is live (systemctl --user start {u}) and close it once it no longer reads failed, or leave it in review (agent-queue move {slug} review) until then"));
            // gate: aq-unit-close
            EX_WATCH_OPEN
        }
    }
}

fn watch_check(i: &Red, p: &dyn Progs, said: &mut Vec<String>) -> i32 {
    let Some(w) = item_watch(&i.tags, &i.title) else {
        return 0;
    };
    if let Some(r) = route_owned(p, &w) {
        said.push(format!(
            "agent-queue: watch {w} routes to {r}, so its close is not probed"
        ));
        return 0;
    }
    let (rc, out) = probe(p, "recheck", &w, "", errored(&i.title));
    if rc == EX_TEMPFAIL {
        said.push(format!("agent-queue: {out}"));
        return EX_TEMPFAIL;
    }
    if rc == 0 {
        if !out.ends_with(" OK") {
            said.push(format!("agent-queue: {out}"));
        }
        return 0;
    }
    let slug = i.slug;
    said.push(format!("agent-queue: {slug} is a red item for watch {w}, and done ok would say that red is gone: {out}. Land its fix with agent-land <N>, which resolves the watch with the PR and closes the item once it reads OK; a PR that fixed one KPI of a many-KPI watch leaves the item in review (agent-queue move {slug} review) until the watch reads OK"));
    // gate: aq-watch-close
    EX_WATCH_OPEN
}

fn cause_check(i: &Red, p: &dyn Progs, causes: &Causes, said: &mut Vec<String>) -> i32 {
    let cs = cause_needs(i);
    if cs.is_empty() {
        return 0;
    }
    let slug = i.slug;
    let Some(out) = red_causes(p, causes) else {
        said.push(format!("agent-queue: {slug}'s cause {} not checked (fleet-triage triage --causes could not be read)", cs.join(" ")));
        return 0;
    };
    let Some(c) = listed(&out, &cs) else {
        return 0;
    };
    let at = match alert_clears(i, p, clock::now()) {
        Ok(Some((at, what))) => format!("{at}, {what}"),
        _ => "<UTC, e.g. 2026-11-22T12:00:00Z>".into(),
    };
    said.push(format!("agent-queue: {slug} is a red item whose cause {c} triage still lists, and done ok with no merge would say that red is gone. Set when its probe can first read the fix (agent-queue set {slug} proves_at={at}) and close it again, or leave it in review (agent-queue move {slug} review) until the red clears"));
    // gate: aq-red-close
    EX_WATCH_OPEN
}

/// watch_gate's unit check: the refusal while systemctl lists the item's unit as failed; a list that cannot be read is a
/// note in `said`, and the landing goes on.
pub(super) fn gate(tags: &str, title: &str, p: &dyn Progs, said: &mut Vec<Said>) -> Option<String> {
    match held(p, item_unit(tags, title)?) {
        Ok(why) => why,
        Err(why) => {
            said.push(Said::Err(format!("agent-land: {why}")));
            None
        }
    }
}

/// item_unit: the unit of a `red` item for triage's fix(unit) row, whose title is `fix(unit): <unit> failed...`
/// (bench/triage.rs unit_rows), else none.
fn item_unit<'a>(tags: &str, title: &'a str) -> Option<&'a str> {
    if !has_word(tags, "red") {
        return None;
    }
    title.strip_prefix("fix(unit): ")?.split_whitespace().next()
}

/// held: why the close of unit `u`'s red is held while systemctl lists `u` as failed, Ok(None) once it does not,
/// Err the note when the list cannot be read (the close goes on).
fn held(p: &dyn Progs, u: &str) -> Result<Option<String>, String> {
    let list = p.failed_units().ok_or_else(|| {
        format!("unit {u} not checked (systemctl --user cannot list the failed units)")
    })?;
    Ok(crate::failed_units::result_of(&list, u)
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
            said[0].starts_with("agent-queue: fix-w is a red item for unit git-sync-notes.service, and done ok would say that red is gone: systemctl --user still lists unit git-sync-notes.service as failed (exit-code)."),
            "{said:?}"
        );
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
        // NEGATIVE CONTROL: no red tag, or a red of another kind, never reads the list.
        let quiet = fake(&[], &[("failed-units", 0, FAILED)]);
        assert_eq!(
            check(&red("cleanup", UNIT), &quiet, &no_file()),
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
        let cleared = fake(&[], &[("failed-units", 0, "")]);
        assert_eq!(gate("red", UNIT, "o/r#42", &cleared), (None, vec![]));
        let unread = fake(&[], &[("failed-units", 1, "")]);
        assert_eq!(
            gate("red", UNIT, "o/r#42", &unread),
            (None, vec![Said::Err("agent-land: unit git-sync-notes.service not checked (systemctl --user cannot list the failed units)".into())])
        );
    }
}
