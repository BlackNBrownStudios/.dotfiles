//! A model's row as route files it: its `#of/` checked against the open epics, under the line's
//! own parent when it names one, its `#why/` made a slug of the reasons list, and the line's own
//! gates and reason copied on, since a model writing the row drops them all.

use super::field;
use super::link::{epic_known, Epic};
use crate::reasons::{self, Reason};
use serde_json::Value;

/// `row` with each `#why/<slug>` made a slug of the reasons list, which notes refuses anything else
/// as (a model cut a slug short, `#why/runtim`, and the line was refused for good). `_`
/// reads as `-`; a prefix of exactly one reason is completed to it, but never to one only a verify
/// pass or fleet-triage gives; any other slug is dropped, so line_words puts the line's own reason
/// back or the intake gate asks for one. With no list (`None`) the row stays as it is.
pub(super) fn why_checked(row: &str, list: Option<&[Reason]>) -> String {
    let Some(list) = list.filter(|_| row.contains("#why/")) else {
        return row.to_string();
    };
    let mut out = Vec::new();
    for t in row.split_whitespace() {
        let Some(slug) = t.strip_prefix("#why/") else {
            out.push(t.to_string());
            continue;
        };
        let slug = slug.replace('_', "-");
        if slug.is_empty() {
            continue;
        }
        let hit = match list.iter().find(|r| r.slug == slug) {
            Some(r) => vec![r.slug.as_str()],
            None => list
                .iter()
                .filter(|r| !r.only && r.slug.starts_with(&slug))
                .map(|r| r.slug.as_str())
                .collect(),
        };
        if let [one] = hit[..] {
            out.push(format!("#why/{one}"));
        }
    }
    out.join(" ")
}

/// Whether `w` is an `#at/`, `#pr/`, `#ask/`, `#hold/` or `#needs/` tag in the whole form its reader takes,
/// so prose naming one (`#at/2026-12-26`, `#pr/12`) is not copied to a row the writer refuses.
fn line_gate(w: &str) -> bool {
    use fleet_base::ere::Ere;
    if let Some(at) = w.strip_prefix("#at/") {
        return crate::at_gate::At::board(at).is_some();
    }
    if w.starts_with("#ask/") {
        return crate::gate::is_ask_gate(w);
    }
    [
        "^#pr/[^/]+/[^/]+/[0-9]+$",
        "^#hold/[A-Za-z0-9][A-Za-z0-9._-]*$",
        "^#needs/[a-z][a-z-]*$",
    ]
    .iter()
    .any(|re| Ere::new(re).is_match(w))
}

/// `row` with the line's `#after/`, `#at/`, `#pr/`, `#ask/`, `#hold/` and `#needs/` gates (a row filed
/// without its #at/ or #ask/ starts at once; without its #needs/, on a machine that cannot run it) and its
/// `#why/` when the row names none (with its priority, with_reason); a row's own `#why/` sets its
/// priority the same way (why_checked, own_reason). A tag in a code span is quoted, not set, and one that ends
/// a clause loses its punctuation.
pub(super) fn line_words(row: &str, line: &str, list: Option<&[Reason]>) -> String {
    let mut r = why_checked(row, list);
    let mut why = String::new();
    let line = fleet_base::ere::Ere::new("`[^`]*`").replace(line, " ", true);
    for t in line.split_whitespace() {
        let t = if t.starts_with('#') {
            t.trim_end_matches([',', '.', ';', ':', ')'])
        } else {
            t
        };
        let gate = ["#at/", "#pr/", "#ask/", "#hold/", "#needs/"]
            .iter()
            .any(|g| t.starts_with(g));
        if gate && !line_gate(t) {
            continue;
        }
        if gate || t.strip_prefix("#after/").is_some_and(|s| !s.is_empty()) {
            if !format!(" {r} ").contains(&format!(" {t} ")) {
                r = format!("{r} {t}");
            }
        } else if t.strip_prefix("#why/").is_some_and(|s| !s.is_empty())
            && why.is_empty()
            && !format!(" {r}").contains(" #why/")
        {
            why = why_checked(t, list);
        }
    }
    if why.is_empty() {
        own_reason(r, list)
    } else {
        with_reason(&r, &why, list)
    }
}

/// `row` at the priority of the reason it names itself, when it types another one. Notes refuses
/// the pair, and by now the line's writer is gone, so the line would be refused on every sweep.
fn own_reason(row: String, list: Option<&[Reason]>) -> String {
    let (Some(slug), Some(typed)) = (reasons::slug_of(&row), reasons::priority_of(&row)) else {
        return row;
    };
    let known = list.and_then(|l| l.iter().find(|r| r.slug == slug));
    if known.is_none_or(|r| r.priority == typed) {
        return row;
    }
    let why = format!("#why/{slug}");
    let bare: Vec<&str> = row
        .split_whitespace()
        .filter(|w| !w.eq_ignore_ascii_case(&why))
        .collect();
    with_reason(&bare.join(" "), &why, list)
}

/// `row` plus the reason, and a priority the row types replaced by the reason's own: notes refuses
/// a row whose reason is another priority's, and the model types a session line #normal whatever
/// reason it gave. A row with no priority gets the reason's too. A slug the list does not
/// have gets the reason alone; so does an epic, which loses a typed priority too.
fn with_reason(row: &str, why: &str, list: Option<&[Reason]>) -> String {
    let epic = fleet_base::ere::Ere::new("^[[:space:]]*(#[^[:space:]]+[[:space:]]+)*epic\\(")
        .is_match(row);
    let slug = why.trim_start_matches("#why/");
    let prio = list
        .filter(|_| !epic)
        .and_then(|l| l.iter().find(|r| r.slug == slug))
        .map(|r| r.priority.as_str());
    if prio.is_none() && !epic {
        return format!("{row} {why}");
    }
    let prio_word = |w: &str| {
        matches!(
            w.to_ascii_lowercase().as_str(),
            "#urgent" | "#high" | "#normal" | "#low"
        )
    };
    let mut out: Vec<String> = row
        .split_whitespace()
        .filter(|w| !prio_word(w))
        .map(String::from)
        .collect();
    out.push(why.to_string());
    out.extend(prio.map(|p| format!("#{p}")));
    out.join(" ")
}

/// `row` with any `#of/` off it that names no open epic of `p`: a bad pick costs the tag, never the row.
pub(super) fn epic_checked(row: &str, p: &str, epics: &[Epic]) -> String {
    let keep = |w: &&str| {
        w.strip_prefix("#of/")
            .is_none_or(|id| epic_known(id, p, epics))
    };
    row.split_whitespace()
        .filter(keep)
        .collect::<Vec<_>>()
        .join(" ")
}

/// The id of the last `#of/<id>` in the words, or "".
pub(super) fn parent_word(text: &str) -> String {
    let last = text
        .split(' ')
        .filter_map(|w| w.strip_prefix("#of/"))
        .rfind(|id| !id.is_empty());
    last.unwrap_or("").to_string()
}

/// The words without any `#of/` tag, one space apart.
fn no_parent(text: &str) -> String {
    text.split(' ')
        .filter(|w| !w.is_empty() && !w.starts_with("#of/"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The id the line's own last `#of/<id>` names, when that is an open row of `p`, epic or not: a
/// session splitting an L row files its children under it, and the model, told to pick only epics,
/// would drop the link (epic_checked), leaving the L row looking unsplit to dispatch.
pub(super) fn own_parent(line: &str, p: &str, board: &Value) -> Option<String> {
    let id = parent_word(line);
    let rows = board["rows"].as_array().into_iter().flatten();
    let open =
        |r: &Value| field(r, "id") == id && field(r, "project") == p && field(r, "state") != "done";
    (!id.is_empty() && rows.into_iter().any(open)).then_some(id)
}

/// A model's row as route files it from `line`: epic_checked, then under the line's own parent
/// when it has one, whatever epic the model picked; then line_words. Each row keeps its own
/// `#size/`; a `#pts/` the model wrote is dropped (retired: notes refuses it). An empty row stays
/// empty, and an `epic(` row keeps its own parent.
pub(super) fn row_checked(
    row: &str,
    p: &str,
    epics: &[Epic],
    line: &str,
    board: &Value,
    list: Option<&[Reason]>,
) -> String {
    let mut r = why_checked(&epic_checked(row, p, epics), list);
    if let Some(of) = own_parent(line, p, board) {
        let bare = no_parent(&r);
        if !bare.is_empty() && !r.starts_with("epic(") {
            r = format!("{bare} #of/{of}");
        }
    }
    if r.is_empty() {
        return r;
    }
    let r = line_words(&r, line, list);
    let kept = r.split_whitespace().filter(|w| !w.starts_with("#pts/"));
    kept.collect::<Vec<_>>().join(" ")
}

/// Does any row name no `#of/` parent? A new epic is filed only when a row would go under it.
pub(super) fn unparented(rows: &[String]) -> bool {
    rows.iter().any(|r| !format!(" {r} ").contains(" #of/"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn list() -> Vec<Reason> {
        crate::reasons::load().expect("the repo's reason list")
    }

    #[test]
    fn why_checked_completes_a_unique_prefix_and_drops_the_rest() {
        let l = list();
        assert_eq!(
            why_checked("fix: x #why/red_mai", Some(&l)),
            "fix: x #why/red-main"
        );
        assert_eq!(why_checked("fix: x #why/zzz #why/", Some(&l)), "fix: x");
        assert_eq!(why_checked("fix: x #why/quick", Some(&l)), "fix: x");
        assert_eq!(
            why_checked("fix: x #why/quick-fault", Some(&l)),
            "fix: x #why/quick-fault"
        );
        assert_eq!(why_checked("fix: x #why/zzz", None), "fix: x #why/zzz");
    }

    #[test]
    fn line_words_copies_whole_gates_and_the_reason() {
        let l = list();
        let line =
            "fix(a): b #after/ar-1, #at/0930 #pr/12 #needs/gpu #ask/AbC12x/a/b. #ask/<id> `#hold/x` #pts/3 #why/red-main";
        let r = line_words("fix(a): b #normal #size/s", line, Some(&l));
        assert_eq!(
            r,
            "fix(a): b #size/s #after/ar-1 #at/0930 #needs/gpu #ask/AbC12x/a/b #why/red-main #high"
        );
    }

    /// The hc-2598 line (ar-13611): a session typed a #normal reason on a #high line, route filed
    /// the line's own words as the row, and notes refused it on every sweep.
    #[test]
    fn line_words_sets_the_priority_of_a_reason_the_row_names_itself() {
        let l = list();
        let w = |r: &str| line_words(r, r, Some(&l));
        let line = "feat(x): land it #high #hold/ci #why/epic-turn #of/hc-1 #owner/agent";
        let settled = w(line);
        assert_eq!(
            settled,
            "feat(x): land it #hold/ci #of/hc-1 #owner/agent #why/epic-turn #normal"
        );
        assert!(crate::reasons::refuse_bad("", line).is_err());
        assert!(crate::reasons::refuse_bad("", &settled).is_ok());
        assert_eq!(
            w("fix(a): b #high #Why/Epic-Turn"),
            "fix(a): b #why/epic-turn #normal"
        );
        // An unknown reason goes: notes would refuse the planner's row for it on every sweep.
        assert_eq!(w("fix(a): b #high #why/zzz"), "fix(a): b #high");
        // NEGATIVE CONTROLS: a matching pair, a reason alone and no list stay.
        for same in [
            "fix(a): b #normal #why/epic-turn #size/s",
            "fix(a): b #why/epic-turn",
        ] {
            assert_eq!(w(same), same);
        }
        assert_eq!(line_words(line, line, None), line);
    }

    #[test]
    fn row_checked_puts_the_row_under_the_lines_own_open_parent() {
        let board = json!({"rows": [{"id": "ar-9", "project": "p", "state": "open"}]});
        let epics = vec![Epic {
            id: "ar-1".into(),
            project: "p".into(),
            line: String::new(),
        }];
        let r = row_checked(
            "fix(a): b #of/ar-1 #of/zz-2",
            "p",
            &epics,
            "x #of/ar-9",
            &board,
            None,
        );
        assert_eq!(r, "fix(a): b #of/ar-9");
        let pts = row_checked("fix(a): b #pts/3 #size/s", "p", &[], "x", &board, None);
        assert_eq!(pts, "fix(a): b #size/s");
        assert_eq!(
            row_checked(
                "epic(a): b #of/ar-1",
                "p",
                &epics,
                "x #of/ar-9",
                &board,
                None
            ),
            "epic(a): b #of/ar-1"
        );
        assert!(unparented(&["a #of/x".into(), "b".into()]) && !unparented(&["a #of/x".into()]));
    }
    // The board the epic cases below read.
    fn board() -> Value {
        json!({"rows": [
            {"id": "gm-1", "project": "game", "type": "epic", "state": "open", "text": "epic(ui): menus"},
            {"id": "gm-2", "project": "game", "type": "epic", "state": "done", "text": "epic(ui): old"},
            {"id": "gm-3", "project": "game", "type": "fix", "state": "open", "text": "fix(ui): a row"},
            {"id": "ap-1", "project": "app", "type": "epic", "state": "doing", "text": "epic(api): auth"},
            {"id": null, "project": "app", "type": "epic", "state": "open", "text": "epic(api): no id"}]})
    }

    fn rc(row: &str, p: &str, line: &str) -> String {
        let b = board();
        let l = list();
        row_checked(
            row,
            p,
            &super::super::link::epics_open(&b),
            line,
            &b,
            Some(&l),
        )
    }

    #[test]
    fn only_open_epics_with_an_id_are_listed_and_own_parent_is_an_open_row_of_the_project() {
        let lines: Vec<String> = super::super::link::epics_open(&board())
            .into_iter()
            .map(|e| e.line)
            .collect();
        assert_eq!(
            lines,
            ["gm-1\tgame\tepic(ui): menus", "ap-1\tapp\tepic(api): auth"]
        );
        let own = |l: &str| own_parent(l, "game", &board());
        assert_eq!(
            own("feat(ui): a child #of/gm-3 #size/s").as_deref(),
            Some("gm-3")
        );
        assert_eq!(own("feat(ui): a child #of/gm-1").as_deref(), Some("gm-1"));
        for id in ["gm-2", "gm-404", "ap-1"] {
            assert_eq!(own(&format!("feat(ui): a child #of/{id}")), None);
        }
        assert_eq!(own("feat(ui): no parent at all"), None);
    }

    #[test]
    fn a_split_row_goes_under_the_lines_parent_and_carries_its_after_and_drops_pts() {
        let line = "feat(ui): the stage cells #of/gm-3 #agent";
        assert_eq!(
            rc("feat(ui): show the cells #size/s #of/gm-1", "game", line),
            "feat(ui): show the cells #size/s #of/gm-3"
        );
        assert_eq!(
            rc("feat(ui): show the legend #size/s", "game", line),
            "feat(ui): show the legend #size/s #of/gm-3"
        );
        assert_eq!(rc("", "game", line), "");
        assert_eq!(
            rc("epic(ui): a new pass #of/gm-1", "game", line),
            "epic(ui): a new pass #of/gm-1"
        );
        assert_eq!(
            rc(
                "feat(ui): show the cells #of/gm-1",
                "game",
                "a line #of/gm-2"
            ),
            "feat(ui): show the cells #of/gm-1"
        );
        assert_eq!(
            rc("feat(ui): show the cells #of/gm-3", "game", "a line"),
            "feat(ui): show the cells"
        );
        assert_eq!(
            rc(
                "feat(ui): show the cells #pts/3 #size/m",
                "game",
                "feat(ui): the cells #pts/5"
            ),
            "feat(ui): show the cells #size/m"
        );
        assert_eq!(
            rc(
                "feat(ui): show the cells #size/m",
                "game",
                "feat(ui): the cells"
            ),
            "feat(ui): show the cells #size/m"
        );
        let line = "feat(ui): the stage cells #of/gm-3 #size/l #after/gm-9 #agent";
        assert_eq!(
            rc("feat(ui): show the cells #size/m", "game", line),
            "feat(ui): show the cells #size/m #of/gm-3 #after/gm-9"
        );
        assert_eq!(
            rc("feat(ui): show the legend #size/s", "game", line),
            "feat(ui): show the legend #size/s #of/gm-3 #after/gm-9"
        );
        assert_eq!(
            rc("feat(ui): show the cells #after/gm-9", "game", line),
            "feat(ui): show the cells #after/gm-9 #of/gm-3"
        );
        assert_eq!(rc("", "game", line), "");
    }

    #[test]
    fn the_lines_whole_gates_are_kept_and_quoted_or_partial_ones_are_not() {
        let line = "fix(ci): own the entry to its end #at/2026-12-26/0900 #pr/org/repo/12 #hold/forge #agent";
        assert_eq!(rc("fix(ci): prove the budget green #size/s", "game", line), "fix(ci): prove the budget green #size/s #at/2026-12-26/0900 #pr/org/repo/12 #hold/forge");
        assert_eq!(
            rc(
                "fix(ci): b #at/2026-12-26/0900",
                "game",
                "fix(ci): b #at/2026-12-26/0900"
            ),
            "fix(ci): b #at/2026-12-26/0900"
        );
        assert_eq!(
            rc(
                "fix(ci): b",
                "game",
                "fix(ci): a row drops its #at/<date> or #at/. gate"
            ),
            "fix(ci): b"
        );
        let needs = "#agent #from/x-1 check(deploy): read the pods #high #at/2026-12-26/0900 #needs/cluster";
        assert_eq!(
            rc("check(deploy): read the pods #normal", "game", needs),
            "check(deploy): read the pods #normal #at/2026-12-26/0900 #needs/cluster"
        );
        assert_eq!(
            rc(
                "fix(ci): b",
                "game",
                "fix(ci): a row drops its #needs/<x> or #needs/ tag, not `#needs/cluster`"
            ),
            "fix(ci): b"
        );
        for bad in [
            "#at/2026-12-26",
            "#at/2026-13-01/0900",
            "#at/2026-02-31/0900",
            "#at/2500",
            "#pr/12",
            "#pr/org/repo",
            "#hold/",
            "`#hold/forge`",
            "`wait #hold/forge`",
            "`#at/0900 or #pr/o/r/1`",
        ] {
            assert_eq!(
                rc(
                    "fix(ci): b",
                    "game",
                    &format!("fix(ci): a row names {bad} in its words")
                ),
                "fix(ci): b",
                "{bad}"
            );
        }
        let clause = "fix(ci): wait (#pr/org/my.repo/12 #hold/forge), then #at/2026-12-26/0900, or #at/0930.";
        assert_eq!(
            rc("fix(ci): b", "game", clause),
            "fix(ci): b #hold/forge #at/2026-12-26/0900 #at/0930"
        );
    }

    #[test]
    fn with_reason_prices_a_row_and_an_epic_takes_the_reason_alone() {
        let l = list();
        let w = |r: &str| with_reason(r, "#why/red-main", Some(&l));
        assert_eq!(
            w("fix(notes): file an epic(x) title as a row #normal"),
            "fix(notes): file an epic(x) title as a row #why/red-main #high"
        );
        assert_eq!(
            w("#agent epic(ui): menus #normal"),
            "#agent epic(ui): menus #why/red-main"
        );
        assert_eq!(w("epic(ui): menus"), "epic(ui): menus #why/red-main");
        assert!(!unparented(&[]));
        assert!(!unparented(&[
            "fix(ui): a #of/gm-3".into(),
            "fix(ui): b #size/s #of/gm-1".into()
        ]));
    }

    #[test]
    fn epic_checked_keeps_only_an_open_epic_of_the_project() {
        let e = super::super::link::epics_open(&board());
        assert_eq!(
            epic_checked("fix(ui): a bug #size/s #of/gm-1 #high", "game", &e),
            "fix(ui): a bug #size/s #of/gm-1 #high"
        );
        for id in ["gm-404", "gm-2", "gm-3", "ap-1"] {
            assert_eq!(
                epic_checked(&format!("fix(ui): a bug #of/{id} #size/s"), "game", &e),
                "fix(ui): a bug #size/s"
            );
        }
        assert_eq!(
            epic_checked("fix(ui): the * menu", "game", &[]),
            "fix(ui): the * menu"
        );
        assert!(!epic_known("gm-1", "game", &[]) && !epic_known("", "game", &e));
        assert_eq!(
            parent_word("fix(ui): a bug #of/gm-1 #size/s #of/gm-5"),
            "gm-5"
        );
        assert_eq!(parent_word("fix(ui): a bug #size/s"), "");
        assert_eq!(
            no_parent("fix(ui): a bug #of/gm-1 #size/s #of/gm-5"),
            "fix(ui): a bug #size/s"
        );
    }

    #[test]
    fn a_cut_why_slug_is_completed_to_its_one_reason() {
        let line = "fix(ui): the cells flicker #agent";
        assert_eq!(
            rc("fix(ui): the cells flicker #why/runtim", "game", line),
            "fix(ui): the cells flicker #why/runtime-fault"
        );
        assert_eq!(
            rc("fix(ui): the cells flicker #why/ru #size/s", "game", line),
            "fix(ui): the cells flicker #why/runtime-fault #size/s"
        );
        assert_eq!(
            rc(
                "fix(ui): the cells flicker #why/runtime_fault",
                "game",
                line
            ),
            "fix(ui): the cells flicker #why/runtime-fault"
        );
        let long = format!("fix(ui): {} #why/runtime-fault", "x".repeat(130));
        let cut = &long[..150];
        let head = &cut[..cut.rfind("#why/").unwrap()];
        assert_eq!(rc(cut, "game", line), format!("{head}#why/runtime-fault"));
    }

    #[test]
    fn an_ambiguous_or_unknown_why_is_dropped_and_the_lines_reason_takes_its_place() {
        assert_eq!(
            rc(
                "fix(ui): a #why/f",
                "game",
                "fix(ui): a #why/requested #agent"
            ),
            "fix(ui): a #why/requested #high"
        );
        assert_eq!(
            rc(
                "fix(ui): a #why/no-such-reason",
                "game",
                "fix(ui): a #agent"
            ),
            "fix(ui): a"
        );
        assert_eq!(
            rc("fix(ui): a #why/fault", "game", "fix(ui): a #why/requested"),
            "fix(ui): a #why/fault"
        );
        assert_eq!(
            rc("fix(ui): a #why/", "game", "fix(ui): a #why/requested"),
            "fix(ui): a #why/requested #high"
        );
        assert_eq!(
            rc("fix(ui): a #why/qu", "game", "fix(ui): a #agent"),
            "fix(ui): a"
        );
        assert_eq!(
            rc("fix(ui): a #why/fi", "game", "fix(ui): a #agent"),
            "fix(ui): a"
        );
        assert_eq!(
            rc("fix(ui): a", "game", "fix(ui): a #why/runtim"),
            "fix(ui): a #why/runtime-fault #high"
        );
        assert_eq!(
            rc("fix(ui): a #why/quick-fault", "game", "fix(ui): a"),
            "fix(ui): a #why/quick-fault"
        );
    }

    #[test]
    fn the_lines_reason_comes_back_with_its_priority_over_the_models() {
        let line = "#agent #from/hc-2207 fix(ci): unity trees go unscheduled #size/m #why/red-main #of/hc-182 #high";
        assert_eq!(
            rc(
                "fix(ci): unity trees go unscheduled #normal #size/m",
                "home",
                line
            ),
            "fix(ci): unity trees go unscheduled #size/m #why/red-main #high"
        );
        assert_eq!(
            rc(
                "feat(ui): a menu #HIGH #size/s",
                "game",
                "feat(ui): a menu #why/feature #normal"
            ),
            "feat(ui): a menu #size/s #why/feature #normal"
        );
        assert_eq!(
            rc("fix(ui): a #low", "game", "fix(ui): a #why/runtim"),
            "fix(ui): a #why/runtime-fault #high"
        );
        assert_eq!(
            rc(
                "fix(ui): a #size/s",
                "game",
                "fix(ui): a #why/red-main #high"
            ),
            "fix(ui): a #size/s #why/red-main #high"
        );
        assert_eq!(
            rc(
                "fix(ui): a #why/fault #normal",
                "game",
                "fix(ui): a #why/red-main #high"
            ),
            "fix(ui): a #why/fault #normal"
        );
    }
}
