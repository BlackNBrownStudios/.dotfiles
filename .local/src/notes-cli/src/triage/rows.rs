//! A model's row as route files it: its `#of/` checked against the open epics, under the line's
//! own parent when it names one, its `#why/` made a slug of the reasons list, and the line's own
//! gates, reason and size copied on, since a model writing the row drops them all.

use super::field;
use super::link::{epic_known, Epic};
use crate::reasons::Reason;
use serde_json::Value;

/// `row` with each `#why/<slug>` made a slug of the reasons list, which notes refuses anything else
/// as (ar-8464: a model cut a slug short, `#why/runtim`, and the line was refused for good). `_`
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

/// Whether `w` is an `#at/`, `#pr/`, `#hold/` or `#needs/` tag in the whole form its reader takes,
/// so prose naming one (`#at/2026-12-26`, `#pr/12`) is not copied to a row the writer refuses.
fn line_gate(w: &str) -> bool {
    use fleet::ere::Ere;
    const DAY: &str = "[0-9]{4}-(0[1-9]|1[0-2])-(0[1-9]|[12][0-9]|3[01])/";
    [
        format!("^#at/({DAY})?([01][0-9]|2[0-3])[0-5][0-9]$"),
        "^#pr/[^/]+/[^/]+/[0-9]+$".into(),
        "^#hold/[A-Za-z0-9][A-Za-z0-9._-]*$".into(),
        "^#needs/[a-z][a-z-]*$".into(),
    ]
    .iter()
    .any(|re| Ere::new(re).is_match(w))
}

/// `row` with the line's `#after/`, `#at/`, `#pr/`, `#hold/` and `#needs/` gates (a row filed
/// without its #at/ starts at once, ar-11238; without its #needs/ on a machine that cannot run it,
/// ar-11375), its `#why/` when the row names none (with its priority, with_reason), and its `#pts/`
/// in place of the row's own when the line files as one row (`rows` 1). A tag in a code span is
/// quoted, not set, and one that ends a clause loses its punctuation.
pub(super) fn line_words(row: &str, line: &str, rows: usize, list: Option<&[Reason]>) -> String {
    let mut r = row.to_string();
    let mut why = String::new();
    let line = fleet::ere::Ere::new("`[^`]*`").replace(line, " ", true);
    for t in line.split_whitespace() {
        let t = if t.starts_with('#') {
            t.trim_end_matches([',', '.', ';', ':', ')'])
        } else {
            t
        };
        let gate = ["#at/", "#pr/", "#hold/", "#needs/"]
            .iter()
            .any(|g| t.starts_with(g));
        if gate && !line_gate(t) {
            continue;
        }
        if gate || t.strip_prefix("#after/").is_some_and(|s| !s.is_empty()) {
            if !format!(" {r} ").contains(&format!(" {t} ")) {
                r = format!("{r} {t}");
            }
        } else if t.strip_prefix("#why/").is_some_and(|s| !s.is_empty()) {
            if why.is_empty() && !format!(" {r}").contains(" #why/") {
                why = why_checked(t, list);
            }
        } else if t.strip_prefix("#pts/").is_some_and(|s| !s.is_empty()) && rows == 1 {
            let kept: Vec<&str> = r
                .split_whitespace()
                .filter(|w| !w.starts_with("#pts/"))
                .collect();
            r = format!("{} {t}", kept.join(" "));
        }
    }
    if why.is_empty() {
        r
    } else {
        with_reason(&r, &why, list)
    }
}

/// `row` plus the reason, and a priority the row types replaced by the reason's own: notes refuses
/// a row whose reason is another priority's, and the model types a session line #normal whatever
/// reason it gave (ar-10096). A row with no priority gets the reason's too. A slug the list does not
/// have gets the reason alone; so does an epic, which loses a typed priority too.
fn with_reason(row: &str, why: &str, list: Option<&[Reason]>) -> String {
    let epic =
        fleet::ere::Ere::new("^[[:space:]]*(#[^[:space:]]+[[:space:]]+)*epic\\(").is_match(row);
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
fn own_parent(line: &str, p: &str, board: &Value) -> Option<String> {
    let id = parent_word(line);
    let rows = board["rows"].as_array().into_iter().flatten();
    let open =
        |r: &Value| field(r, "id") == id && field(r, "project") == p && field(r, "state") != "done";
    (!id.is_empty() && rows.into_iter().any(open)).then_some(id)
}

/// A model's row as route files it from `line`: epic_checked, then under the line's own parent
/// when it has one, whatever epic the model picked; then line_words (`rows`: how many rows the
/// line files as). An empty row stays empty, and an `epic(` row keeps its own parent.
pub(super) fn row_checked(
    row: &str,
    p: &str,
    epics: &[Epic],
    line: &str,
    board: &Value,
    rows: usize,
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
        r
    } else {
        why_checked(&line_words(&r, line, rows, list), list)
    }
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
    fn line_words_copies_whole_gates_the_reason_and_the_size() {
        let l = list();
        let line =
            "fix(a): b #after/ar-1, #at/0930 #pr/12 #needs/gpu `#hold/x` #pts/3 #why/red-main";
        let r = line_words("fix(a): b #normal #pts/1", line, 1, Some(&l));
        assert_eq!(
            r,
            "fix(a): b #after/ar-1 #at/0930 #needs/gpu #pts/3 #why/red-main #high"
        );
        let two = line_words("fix(a): b #pts/1", "x #pts/3", 2, Some(&l));
        assert_eq!(two, "fix(a): b #pts/1");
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
            1,
            None,
        );
        assert_eq!(r, "fix(a): b #of/ar-9");
        assert_eq!(
            row_checked(
                "epic(a): b #of/ar-1",
                "p",
                &epics,
                "x #of/ar-9",
                &board,
                1,
                None
            ),
            "epic(a): b #of/ar-1"
        );
        assert!(unparented(&["a #of/x".into(), "b".into()]) && !unparented(&["a #of/x".into()]));
    }
}
