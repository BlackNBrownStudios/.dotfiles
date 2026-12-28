//! The board tags a plan phase line carries (ar-11450): `#needs/<x>` becomes its item's `needs:<x>`
//! and `#at/<date>/<HHMM>` (or `#at/<HHMM>`) its `at:` hold, as `(at ...)` sets one; read as words of
//! the line, the phase would start early or on a host that cannot run it. Any other gate tag a row can
//! carry (`#after/`, `#ask/`, `#pr/`, `#hold/`, `#rbw/`, `#nightly/`, `#outbox/`) refuses the plan: add
//! --plan carries none of them. A tag inside a code span is prose and is not read.

use super::tags::queue_tag;

/// What a phase line's tags put on its item.
#[derive(Debug, Default, PartialEq)]
pub(super) struct LineTags {
    /// The `at:` hold of its `#at/` tag.
    pub at: Option<String>,
    /// Its `needs:<x>` tags, in line order.
    pub needs: Vec<String>,
}

/// The board tags of `s` without their `#`: a `#` at the start or after a space or `(`, then a letter,
/// up to a space, `,`, `;` or `)`, with no closing `.`; none inside a code span.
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

/// The tags of phase `n`'s line read onto its item, or the refusal naming the first it cannot carry.
pub(super) fn line_tags(n: u64, name: &str) -> Result<LineTags, String> {
    let mut lt = LineTags::default();
    for t in hashtags(name) {
        if let Some(x) = t.strip_prefix("needs/") {
            let need = format!("needs:{x}");
            if !x.is_empty() && !lt.needs.contains(&need) {
                lt.needs.push(need);
            }
            continue;
        }
        if t.starts_with("at/") {
            let at = queue_tag(t, &|_| Vec::new()).ok_or(format!(
                "phase {n}: #{t} names no time the queue reads; write #at/YYYY-MM-DD/HHMM or (at YYYY-MM-DD HH:MM)"
            ))?;
            if lt.at.as_ref().is_some_and(|a| *a != at) {
                return Err(format!(
                    "phase {n}: more than one #at/ tag; hold the phase to one time"
                ));
            }
            lt.at = Some(at);
            continue;
        }
        let gate = ["after/", "outbox/", "ask/"]
            .iter()
            .any(|g| t.starts_with(*g))
            || queue_tag(t, &|_| Vec::new()).is_some();
        if gate {
            return Err(format!("phase {n}: #{t} is a board gate add --plan does not carry onto the phase's item, so the phase would start without it; take it off the line and queue the phase with its wait: agent-queue add --plan <plan> --phase P{n} --after <row id or item slug>, or --tags <its queue form>"));
        }
    }
    Ok(lt)
}

#[cfg(test)]
mod tests {
    use super::{line_tags, LineTags};

    fn ok(name: &str) -> LineTags {
        line_tags(2, name).unwrap()
    }

    #[test]
    fn a_needs_tag_and_a_start_tag_are_read_onto_the_item() {
        assert_eq!(
            ok("P2 restart the server #size/s #why/fault #needs/cluster #at/2026-12-23/0300"),
            LineTags {
                at: Some("at:2026-12-23T03:00".into()),
                needs: vec!["needs:cluster".into()],
            }
        );
        assert_eq!(ok("P2 b (#needs/gpu, #needs/gpu)").needs, vec!["needs:gpu"]);
        assert_eq!(ok("P2 b #at/0900.").at.as_deref(), Some("at:09:00"));
    }

    #[test]
    fn prose_a_pr_tick_and_a_code_span_are_no_tag() {
        // NEGATIVE CONTROL: a PR number, an owner/repo#N, a code span and a tag that is no gate read as none.
        assert_eq!(
            ok("P2 b (#6784) o/r#12 `#needs/x #after/ar-1` #size/s #why/fault"),
            LineTags::default()
        );
    }

    #[test]
    fn a_gate_it_cannot_carry_or_a_bad_time_refuses_the_plan() {
        for t in ["after/ar-7", "ask/A1", "pr/o/r/12", "hold/mac", "outbox/x"] {
            let e = line_tags(2, &format!("P2 b #{t}")).unwrap_err();
            assert!(
                e.starts_with(&format!("phase 2: #{t} is a board gate")),
                "{e}"
            );
        }
        assert_eq!(
            line_tags(2, "P2 b #at/tomorrow").unwrap_err(),
            "phase 2: #at/tomorrow names no time the queue reads; write #at/YYYY-MM-DD/HHMM or (at YYYY-MM-DD HH:MM)"
        );
        assert!(line_tags(2, "P2 b #at/0900 #at/1000").is_err());
    }
}
