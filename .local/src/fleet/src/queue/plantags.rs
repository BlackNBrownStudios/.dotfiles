//! The board tags a plan phase line carries (ar-11450): `#needs/<x>` becomes its item's `needs:<x>`
//! and `#at/<date>/<HHMM>` (or `#at/<HHMM>`) its `at:` hold, as `(at ...)` sets one; read as words of
//! the line, the phase would start early or on a host that cannot run it. A tag inside a code span is
//! prose and is not read. plan::groups reads what it can ([`line_tags`]), so an item's after: still
//! resolves (phaseresolve); add --plan refuses what it cannot carry ([`refusal`]).

use super::tags::queue_tag;

/// What a phase line's tags put on its item.
#[derive(Debug, Default, PartialEq)]
pub(super) struct LineTags {
    /// The `at:` hold of its first `#at/` tag that names a time.
    pub at: Option<String>,
    /// Its `needs:<x>` tags, in line order, each once.
    pub needs: Vec<String>,
}

/// The board tags of `s` without their `#`: a `#` at the start or after a space or `(`, then a letter,
/// up to a space, `,`, `;`, `)` or a backtick, with no closing `.`; none inside a code span.
fn hashtags(s: &str) -> Vec<&str> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut ticks = 0;
    for i in 0..b.len() {
        if b[i] == b'`' {
            ticks += 1;
        }
        let starts = b[i] == b'#'
            && ticks % 2 == 0
            && (i == 0 || matches!(b[i - 1], b' ' | b'('))
            && b.get(i + 1).is_some_and(u8::is_ascii_alphabetic);
        if !starts {
            continue;
        }
        let rest = &s[i + 1..];
        let end = rest
            .find(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | ')' | '`'))
            .unwrap_or(rest.len());
        out.push(rest[..end].trim_end_matches('.'));
    }
    out
}

/// The `at:` hold an `at/` tag names, None for any other tag or one that names no time.
fn at_of(t: &str) -> Option<String> {
    if t.starts_with("at/") {
        queue_tag(t, &|_| Vec::new())
    } else {
        None
    }
}

/// The tags of a phase line read onto its item.
pub(super) fn line_tags(name: &str) -> LineTags {
    let mut lt = LineTags::default();
    for t in hashtags(name) {
        if let Some(x) = t.strip_prefix("needs/") {
            let need = format!("needs:{x}");
            if !x.is_empty() && !lt.needs.contains(&need) {
                lt.needs.push(need);
            }
        } else if lt.at.is_none() {
            lt.at = at_of(t);
        }
    }
    lt
}

/// Why add --plan refuses open phase `n`'s line: an `#at/` that names no time, two times (its
/// `(at ...)` marker's is `marker`), or a gate tag its item cannot carry. A line kept on a board row
/// (`has_row`) leaves its gates to the row, which holds them.
pub(super) fn refusal(n: u64, name: &str, marker: Option<&str>, has_row: bool) -> Option<String> {
    let mut at = marker.map(str::to_string);
    for t in hashtags(name) {
        if t.starts_with("at/") {
            let Some(a) = at_of(t) else {
                return Some(format!("phase {n}: #{t} names no time the queue reads; write #at/YYYY-MM-DD/HHMM or (at YYYY-MM-DD HH:MM)"));
            };
            if at.as_ref().is_some_and(|o| *o != a) {
                return Some(format!(
                    "phase {n}: its line names two start times; hold the phase to one"
                ));
            }
            at = Some(a);
            continue;
        }
        let gate = ["after/", "outbox/", "ask/"]
            .iter()
            .any(|g| t.starts_with(*g))
            || queue_tag(t, &|_| Vec::new()).is_some();
        if gate && !has_row {
            return Some(format!("phase {n}: #{t} is a board gate add --plan does not carry onto the phase's item, so the phase would start without it; take it off the line and queue the phase with its wait: agent-queue add --plan <plan> --phase P{n} --after <row id or item slug>, or --tags <its queue form>"));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{line_tags, refusal, LineTags};

    #[test]
    fn a_needs_tag_and_a_start_tag_are_read_onto_the_item() {
        assert_eq!(
            line_tags(
                "P2 restart the server #size/s #why/fault #needs/cluster #at/2026-12-23/0300"
            ),
            LineTags {
                at: Some("at:2026-12-23T03:00".into()),
                needs: vec!["needs:cluster".into()],
            }
        );
        assert_eq!(
            line_tags("P2 b (#needs/gpu, #needs/gpu)").needs,
            vec!["needs:gpu"]
        );
        assert_eq!(line_tags("P2 b #at/0900.").at.as_deref(), Some("at:09:00"));
        // A gate or an unread time is no tag here: only add --plan refuses it.
        assert_eq!(line_tags("P2 b #after/ar-7 #at/x"), LineTags::default());
    }

    #[test]
    fn prose_a_pr_tick_and_a_code_span_are_no_tag() {
        // NEGATIVE CONTROL: a PR number, an owner/repo#N, a code span and a tag that is no gate read as none.
        let s = "P2 b (#6784) o/r#12 `#needs/x #after/ar-1` #size/s #why/fault";
        assert_eq!(line_tags(s), LineTags::default());
        assert_eq!(refusal(2, s, None, false), None);
    }

    #[test]
    fn a_gate_it_cannot_carry_or_a_bad_time_is_refused_and_a_rows_gate_is_not() {
        for t in ["after/ar-7", "ask/A1", "pr/o/r/12", "hold/mac", "outbox/x"] {
            let line = format!("P2 b #{t}");
            let e = refusal(2, &line, None, false).unwrap();
            assert!(
                e.starts_with(&format!("phase 2: #{t} is a board gate")),
                "{e}"
            );
            // A line kept on its board row: the row holds the gate.
            assert_eq!(refusal(2, &line, None, true), None, "{t}");
        }
        assert_eq!(
            refusal(2, "P2 b #at/tomorrow", None, true).unwrap(),
            "phase 2: #at/tomorrow names no time the queue reads; write #at/YYYY-MM-DD/HHMM or (at YYYY-MM-DD HH:MM)"
        );
        let two = Some("phase 2: its line names two start times; hold the phase to one");
        assert_eq!(
            refusal(2, "P2 b #at/0900 #at/1000", None, false).as_deref(),
            two
        );
        let marker = Some("at:2026-12-23T03:00");
        assert_eq!(
            refusal(2, "P2 b #at/2026-12-24/0300", marker, false).as_deref(),
            two
        );
        assert_eq!(
            refusal(2, "P2 b #at/2026-12-23/0300 #needs/x", marker, false),
            None
        );
    }
}
