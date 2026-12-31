//! An agent-hold resource read with no evaluator: the check hold_pending asks, and the hold:<resource>
//! tags of an item outside queued/, which the listing judges no hold for (ar-12197).

use super::{item_grant_names, run};
use crate::queue::gatetag;

/// hold_pending asked of the agent-hold at `bin`, with no evaluator: who holds `res` and why, or
/// nothing once it is free or grants one of `names`. A check that fails holds.
pub(super) fn pending(bin: &str, res: &str, names: &str) -> String {
    let mut args = vec!["check", res, "--no-caller"];
    if !names.is_empty() {
        args.push("--for");
        args.extend(names.split_whitespace());
    }
    let (rc, out) = run(bin, &args, &[]);
    match rc {
        0 => String::new(),
        1 if !out.is_empty() => out
            .strip_prefix(&format!("held: {res} "))
            .unwrap_or(&out)
            .to_string(),
        _ => format!("agent-hold check failed, exit {rc}"),
    }
}

/// resource_held: the first hold gate (`hold/<resource>`, or `hold:` as items written before P4 say) of `tags` that holds the item at `file` now, as
/// `<tag> (<who holds it and why>)`, the words tag_hold gives a queued item; None while each is free or
/// grants the item (its grant names, one check a tag). For a reader with no evaluator and an item
/// outside queued/, which the listing judges no hold for: dispatch's parked-PR owner (ar-12197).
pub fn resource_held(bin: &str, tags: &str, file: &str) -> Option<String> {
    let mut names: Option<String> = None;
    tags.split_whitespace()
        .filter_map(|t| Some((t, gatetag::hold_res(t)?)))
        .find_map(|(t, res)| {
            let names = names.get_or_insert_with(|| item_grant_names(file));
            let why = pending(bin, &res, names);
            (!why.is_empty()).then(|| format!("{t} ({why})"))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::fixture::script;
    use fleet_base::test_util::Scratch;

    #[test]
    fn resource_held_names_the_first_hold_tag_in_force_and_passes_one_free_or_granted() {
        let s = Scratch::new("resource-held");
        let item = s.0.join("q/review/x.md");
        crate::queue::fixture::item_file(&item, "x", "row: ar:ar-7\ntitle: t\n", "body\n");
        let f = item.display().to_string();
        // rewrites is held but grants ar-7; paused is held for everyone; any other is free.
        let bin = script(
            &s.0.join("bin/hold"),
            "case \"$2 $*\" in\n\
             rewrites*--for*ar-7*) exit 0;;\n\
             rewrites*|paused*) echo \"held: $2 since 2026-12-28 by human: wait\"; exit 1;;\n\
             esac\nexit 0",
        );
        assert_eq!(
            resource_held(&bin, "at:09:00 hold:free hold:paused", &f).as_deref(),
            Some("hold:paused (since 2026-12-28 by human: wait)")
        );
        assert_eq!(resource_held(&bin, "hold:free hold:rewrites", &f), None);
        assert_eq!(resource_held(&bin, "ask:A1 hold: needs:x", &f), None);
        // A check that cannot run holds, as hold_pending says.
        let gone = s.0.join("bin/none").display().to_string();
        assert_eq!(
            resource_held(&gone, "hold:free", &f).as_deref(),
            Some("hold:free (agent-hold check failed, exit 127)")
        );
    }
}
