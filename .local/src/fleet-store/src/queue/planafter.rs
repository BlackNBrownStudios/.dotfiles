//! The `(after ...)` text of a plan phase line that opens with no phase label (`2`, `1b`) yet is written as a
//! wait on a PR, a row or a phase (ar-11241): add --plan refuses it, where read as no marker its phase
//! would start at once. Prose such as `(after the session line)` stays words of the line.

use super::plan::{after_at, before_needs, before_semicolon};

/// Whether the body of an `(after ...)` that opens with no phase number is still written as a wait: it
/// names a `; needs <result>`, or before its `;` a PR (`#12`, `PR 12`), a phase (`P2`, `phase 2`), or a
/// row or item id (`ar-7`, `<plan>-p2`). Any other is prose of the line, `(after the session line)`.
fn names_wait(body: &str) -> bool {
    let head = before_semicolon(body);
    let pr = head
        .as_bytes()
        .windows(2)
        .any(|w| w[0] == b'#' && w[1].is_ascii_digit());
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    // A phase label: digits, or a sub-phase's digits and one letter (`1b`, ar-11893).
    let number = |s: &str| {
        digits(s)
            || s.strip_suffix(|c: char| c.is_ascii_lowercase())
                .is_some_and(digits)
    };
    let lower_p = |s: &str| number(s.strip_prefix('p').unwrap_or(s));
    let words: Vec<&str> = head
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
        .filter(|w| !w.is_empty())
        .collect();
    let named = words.windows(2).any(|w| {
        ["phase", "phases", "pr", "prs"].contains(&w[0].to_ascii_lowercase().as_str())
            && lower_p(&w[1].to_ascii_lowercase())
    });
    let one = |w: &&str| {
        w.strip_prefix('P').is_some_and(number)
            || (w.starts_with(|c: char| c.is_ascii_lowercase())
                && !w.bytes().any(|c| c.is_ascii_uppercase())
                && w.split('-').skip(1).any(lower_p))
    };
    pr || named || words.iter().any(one) || before_needs(body).len() < body.len()
}

/// The body of the line's first `(after ...)` that is written as a wait and names no phase number
/// ([`names_wait`]): read as no marker, its phase would start at once (ar-11241).
pub(super) fn unread_after(s: &str) -> Option<&str> {
    s.match_indices("(after ")
        .filter(|(i, _)| after_at(s.as_bytes(), *i).is_none())
        .map(|(i, m)| {
            let rest = &s[i + m.len()..];
            &rest[..rest.find(')').unwrap_or(rest.len())]
        })
        .find(|body| names_wait(body))
}

#[cfg(test)]
mod tests {
    use super::unread_after;

    fn unread(body: &str) -> Option<String> {
        unread_after(&format!("P1 a (after {body})")).map(str::to_string)
    }

    #[test]
    fn a_wait_on_a_pr_a_row_or_a_phase_is_unread_and_prose_is_not() {
        for body in [
            "#6784; needs its `build_run`",
            "ar-11029",
            "ar-6697 lands",
            "o/r#12",
            "PR #5191 and private #326 land: same registry",
            "ucp-4319-p2",
            "`some-plan-p7`",
            "tpo-p3, #2532",
            "row ar-7",
            "ar-7's merge",
            "PR 5191 lands",
            "Phase 1",
            "phase P2",
            "phases P1, P2",
            "outreach Phase 2",
            "mighty-dawn P9",
            "the P1b run",
            "phase 1b",
            "some-plan-p1b",
            "the gate; needs its table",
        ] {
            assert_eq!(unread(body).as_deref(), Some(body), "{body}");
        }
        for prose in [
            "the session line",
            "the human's token",
            "GO",
            "in-flight work",
            "UTF-8 output",
            "a p99 drop",
            "the 2-1 vote",
        ] {
            assert_eq!(unread(prose), None, "{prose}");
        }
    }

    #[test]
    fn a_good_marker_does_not_hide_an_unread_one_and_an_unclosed_one_is_read() {
        assert_eq!(
            unread_after("P2 b (after 1; needs a) (after #5)"),
            Some("#5")
        );
        assert_eq!(unread_after("P1 a (after ar-7"), Some("ar-7"));
        assert_eq!(unread_after("P2 b (after 1; needs a)"), None);
        assert_eq!(unread_after("P2 b (after 1b; needs a)"), None);
        assert_eq!(unread_after("P2 b (after P1b, 1c; needs a)"), None);
    }
}
