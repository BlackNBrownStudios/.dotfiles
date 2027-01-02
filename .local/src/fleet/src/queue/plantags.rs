//! The board tags a plan phase line carries (ar-11450): `#needs/<x>` becomes its item's `needs:<x>`,
//! `#size/<x>` its `size/<x>`, which the row it files carries (ar-11986), and `#at/<date>/<HHMM>` (or
//! `#at/<HHMM>`) its `at/` hold, as `(at ...)` sets one; read as words of
//! the line, the phase would start early or on a host that cannot run it. A tag inside a code span is
//! prose and is not read. plan::groups reads what it can ([`line_tags`]), so an item's after: still
//! resolves (phaseresolve); add --plan refuses what it cannot carry ([`refusal`]). A line that says
//! in words it waits on a time ("merge nothing before 2026-12-29 22:00Z", [`prose_at`]) holds the same
//! way: ar-11799 started 23 hours early with its time only in prose (ar-11861).

use super::tags::{item_gates, time_gate};
use agent_core::at_gate::At;
use fleet_base::clock;

/// The words that make the time after them a start no earlier than it, never a deadline ("done
/// before X" is one), each ending in the space the time follows.
const HOLD_WORDS: [&str; 4] = [
    "nothing before ",
    "not before ",
    "no earlier than ",
    "waits on ",
];

/// What a phase line's tags put on its item.
#[derive(Debug, Default, PartialEq)]
pub(super) struct LineTags {
    /// The `at/` hold of its first `#at/` tag that names a time.
    pub at: Option<String>,
    /// Its `needs:<x>` tags, in line order, each once.
    pub needs: Vec<String>,
    /// Its first `#size/<x>` tag, as `size/<x>`.
    pub size: Option<String>,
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

/// `size/<x>`, `x` letters and digits: a size the board reads.
fn size_word(t: &str) -> bool {
    t.strip_prefix("size/")
        .is_some_and(|x| !x.is_empty() && x.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// The first `size/<x>` of an item's tags: the size its plan line gave, which the row it files carries
/// on its header, so the row's budget and pick read it; a row filed with none lost it (ar-11986).
pub(super) fn size_tag(tags: &str) -> Option<&str> {
    tags.split_whitespace().find(|t| size_word(t))
}

/// The time gate an `at/` tag names, None for any other tag or one that names no real time.
fn at_of(t: &str) -> Option<String> {
    let at = At::board(t.strip_prefix("at/")?)?;
    Some(format!("at/{}", at.board_form()))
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
        } else if t.starts_with("size/") {
            if lt.size.is_none() && size_word(t) {
                lt.size = Some(t.to_string());
            }
        } else if lt.at.is_none() {
            lt.at = at_of(t);
        }
    }
    lt.at = lt.at.or_else(|| prose_at(name).ok().flatten());
    lt
}

/// The `at/` hold a line's words give: a [`HOLD_WORDS`] phrase outside a code span, then
/// `YYYY-MM-DD HH:MM` (or `T` between them) in local time, or the same ending in `Z` or ` UTC` in
/// UTC, read as the local minute the hold tags compare against. Ok(None) with no such phrase or
/// one that names no date ("not before the deploy"); Err with the words after a phrase that names a
/// date in no form read here ("not before 2026-12-29", "9:00"), which add --plan refuses.
pub(super) fn prose_at(name: &str) -> Result<Option<String>, String> {
    let lower = name.to_ascii_lowercase();
    let b = lower.as_bytes();
    let mut ticks = 0;
    for i in 0..b.len() {
        if b[i] == b'`' {
            ticks += 1;
        }
        if ticks % 2 == 1 || (i > 0 && b[i - 1].is_ascii_alphanumeric()) {
            continue;
        }
        let Some(w) = HOLD_WORDS.iter().find(|w| b[i..].starts_with(w.as_bytes())) else {
            continue;
        };
        let rest = &name[i + w.len()..];
        if let Some(at) = time_at(rest) {
            if let Some(zone) = other_zone(rest) {
                return Err(format!("{}{} {}", w, &rest[..16], zone));
            }
            return Ok(Some(at));
        }
        let rb = rest.as_bytes();
        if rb.len() >= 5 && rb[..4].iter().all(u8::is_ascii_digit) && rb[4] == b'-' {
            let shown: String = rest
                .chars()
                .take_while(|c| !matches!(c, ',' | ';' | ')'))
                .take(20)
                .collect();
            return Err(format!("{}{}", w, shown.trim_end()));
        }
    }
    Ok(None)
}

/// The zone word after the time `s` opens with when it is one [`time_at`] does not read (`PST`,
/// `PT`, `CET`): two to four capitals, so the hold is refused instead of read as local.
fn other_zone(s: &str) -> Option<&str> {
    let w = s.get(16..)?.strip_prefix(' ')?;
    let end = w
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(w.len());
    let z = &w[..end];
    ((2..=4).contains(&z.len()) && z != "UTC" && z.bytes().all(|b| b.is_ascii_uppercase()))
        .then_some(z)
}

/// The `at/YYYY-MM-DD/HHMM` (local) that `s` opens with, as [`prose_at`] reads it.
fn time_at(s: &str) -> Option<String> {
    let t = s.get(..16)?;
    let tb = t.as_bytes();
    if !matches!(tb[10], b' ' | b'T') {
        return None;
    }
    let local = time_gate(&format!("{}T{}", &t[..10], &t[11..]))?;
    let utc = s.as_bytes().get(16) == Some(&b'Z')
        || s.get(16..20)
            .is_some_and(|u| u.eq_ignore_ascii_case(" utc"));
    if !utc {
        return Some(local);
    }
    let e = clock::from_utc_iso(&format!("{}T{}:00Z", &t[..10], &t[11..])).ok()?;
    time_gate(&clock::local_minute(e))
}

/// Why add --plan refuses open phase `n`'s line: an `#at/` that names no time, two times (its
/// `(at ...)` marker's is `marker`), or a gate tag its item cannot carry. A line kept on a board row
/// (`has_row`) leaves its gates to the row, which holds them.
pub(super) fn refusal(n: &str, name: &str, marker: Option<&str>, has_row: bool) -> Option<String> {
    let two = || {
        Some(format!(
            "phase {n}: its line names two start times; hold the phase to one"
        ))
    };
    let mut at = marker.map(str::to_string);
    match prose_at(name) {
        Err(words) => return Some(format!("phase {n}: its line says \"{words}\", a time the queue does not read; write YYYY-MM-DD HH:MM (local), the same with Z for UTC, or (at YYYY-MM-DD HH:MM)")),
        Ok(Some(p)) if at.as_ref().is_some_and(|o| *o != p) => return two(),
        Ok(Some(p)) => at = Some(p),
        Ok(None) => {}
    }
    for t in hashtags(name) {
        if t.starts_with("at/") {
            let Some(a) = at_of(t) else {
                return Some(format!("phase {n}: #{t} names no time the queue reads; write #at/YYYY-MM-DD/HHMM or (at YYYY-MM-DD HH:MM)"));
            };
            if at.as_ref().is_some_and(|o| *o != a) {
                return two();
            }
            at = Some(a);
            continue;
        }
        let gate = ["after/", "outbox/", "ask/"]
            .iter()
            .any(|g| t.starts_with(*g))
            || item_gates(t, &|_| Vec::new()).is_some();
        if gate && !has_row {
            return Some(format!("phase {n}: #{t} is a board gate add --plan does not carry onto the phase's item, so the phase would start without it; take it off the line and queue the phase with its wait: agent-queue add --plan <plan> --phase P{n} --after <row id or item slug>, or --tags <its queue form>"));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{line_tags, prose_at, refusal, time_gate, LineTags};
    use fleet_base::clock;

    #[test]
    fn waits_on_a_date_is_a_hold_and_an_unread_date_is_refused() {
        let line = "P7c judge the snapshots: waits on 2027-01-06 09:00";
        assert_eq!(line_tags(line).at.as_deref(), Some("at/2027-01-06/0900"));
        assert_eq!(refusal("7c", line, None, false), None);
        let bad = "P7c judge the snapshots: waits on 2027-01-06";
        assert!(refusal("7c", bad, None, false)
            .unwrap()
            .contains("a time the queue does not read"));
        for text in [
            "P9 fix the filer `waits on 2027-01-06 09:00`",
            "P9 waits on the deploy",
            "P9 awaits on 2027-01-06 09:00",
        ] {
            assert_eq!(line_tags(text).at, None, "{text}");
            assert_eq!(refusal("9", text, None, false), None, "{text}");
        }
        assert!(refusal("7c", line, Some("at/2027-01-07/0900"), false)
            .unwrap()
            .contains("two start times"));
        let pst = "P7c judge: waits on 2027-01-06 09:00 PST";
        assert!(refusal("7c", pst, None, false)
            .unwrap()
            .contains("09:00 PST"));
        assert_eq!(line_tags(pst).at, None);
        assert_eq!(
            line_tags("P7c waits on 2027-01-06 09:00 UTC").at,
            prose_at("P7c not before 2027-01-06 09:00Z").unwrap()
        );
        assert_eq!(
            line_tags("P7c waits on 2027-01-06 09:00 then judge")
                .at
                .as_deref(),
            Some("at/2027-01-06/0900")
        );
    }

    /// The local `at/` gate of the UTC minute `utc` (`YYYY-MM-DDTHH:MM`), as the test host's zone reads it.
    fn local_of(utc: &str) -> String {
        time_gate(&clock::local_minute(
            clock::from_utc_iso(&format!("{utc}:00Z")).unwrap(),
        ))
        .unwrap()
    }

    #[test]
    fn a_line_that_says_it_waits_on_a_time_holds_on_it() {
        // ar-11861: P2's line, the time only in prose; Z is UTC, no Z local.
        let p2 = "P2 chore(ci): delete the picker (after 1; needs a day of merge queue runs on it: merge nothing before 2026-12-29 22:00Z, and only if the Results check passes) #size/m";
        assert_eq!(line_tags(p2).at, Some(local_of("2026-12-29T22:00")));
        let utc = "P2 b nothing before 2026-12-29 22:00 UTC";
        assert_eq!(line_tags(utc).at, Some(local_of("2026-12-29T22:00")));
        assert_eq!(
            prose_at("P3 b, Not before 2026-12-30T09:15."),
            Ok(Some("at/2026-12-30/0915".into()))
        );
        assert_eq!(
            prose_at("P3 b no earlier than 2026-12-30 09:15"),
            Ok(Some("at/2026-12-30/0915".into()))
        );
        // A tag still wins over the words when both name the same time; two times are refused.
        let both = "P2 b #at/2026-12-30/0915 not before 2026-12-30 09:15";
        assert_eq!(line_tags(both).at.as_deref(), Some("at/2026-12-30/0915"));
        assert_eq!(refusal("2", both, None, false), None);
        assert_eq!(
            refusal(
                "2",
                "P2 b (at 2026-12-30 09:00) not before 2026-12-30 09:15",
                Some("at/2026-12-30/0900"),
                true
            )
            .as_deref(),
            Some("phase 2: its line names two start times; hold the phase to one")
        );
    }

    #[test]
    fn a_deadline_a_code_span_or_a_bad_time_is_no_hold() {
        // NEGATIVE CONTROL: "before" alone is a deadline, a code span is prose about the phrase, and a
        // time that does not read, or a word that only ends in the phrase, holds nothing.
        for s in [
            "P2 b, land it before 2026-12-29 22:00Z",
            "P2 b says `merge nothing before 2026-12-29 22:00Z`",
            "P2 b not before the deploy",
            "P2 b cannot before 2026-12-29 22:00",
        ] {
            assert_eq!(prose_at(s), Ok(None), "{s}");
            assert_eq!(refusal("2", s, None, false), None, "{s}");
        }
    }

    #[test]
    fn a_hold_phrase_on_a_date_it_cannot_read_is_refused() {
        // A date with no time, a one-digit hour or a bad month would start the phase at once.
        for (s, words) in [
            (
                "P2 b not before 2026-12-29, then land",
                "not before 2026-12-29",
            ),
            (
                "P2 b merge nothing before 2026-12-29 9:00Z",
                "nothing before 2026-12-29 9:00Z",
            ),
            (
                "P2 b not before 2026-13-29 22:00",
                "not before 2026-13-29 22:00",
            ),
        ] {
            assert_eq!(line_tags(s).at, None, "{s}");
            let e = refusal("2", s, None, true).unwrap();
            assert!(
                e.starts_with(&format!("phase 2: its line says \"{words}\"")),
                "{e}"
            );
        }
    }

    #[test]
    fn a_needs_tag_and_a_start_tag_are_read_onto_the_item() {
        assert_eq!(
            line_tags(
                "P2 restart the server #size/s #why/fault #needs/cluster #at/2026-12-23/0300"
            ),
            LineTags {
                at: Some("at/2026-12-23/0300".into()),
                needs: vec!["needs:cluster".into()],
                size: Some("size/s".into()),
            }
        );
        // ar-11986: the first size is the row's; one with no size word is none.
        assert_eq!(
            line_tags("P2 b #size/m #size/s").size.as_deref(),
            Some("size/m")
        );
        assert_eq!(line_tags("P2 b #size/ #size/s.x").size, None);
        assert_eq!(
            line_tags("P2 b (#needs/gpu, #needs/gpu)").needs,
            vec!["needs:gpu"]
        );
        assert_eq!(line_tags("P2 b #at/0900.").at.as_deref(), Some("at/0900"));
        // A gate or an unread time is no tag here: only add --plan refuses it.
        assert_eq!(line_tags("P2 b #after/ar-7 #at/x"), LineTags::default());
    }

    #[test]
    fn prose_a_pr_tick_and_a_code_span_are_no_tag() {
        // NEGATIVE CONTROL: a PR number, an owner/repo#N, a code span and a tag that is no gate read as none.
        let s = "P2 b (#6784) o/r#12 `#needs/x #after/ar-1 #size/l` #why/fault";
        assert_eq!(line_tags(s), LineTags::default());
        assert_eq!(refusal("2", s, None, false), None);
    }

    #[test]
    fn a_gate_it_cannot_carry_or_a_bad_time_is_refused_and_a_rows_gate_is_not() {
        for t in ["after/ar-7", "ask/A1", "pr/o/r/12", "hold/mac", "outbox/x"] {
            let line = format!("P2 b #{t}");
            let e = refusal("2", &line, None, false).unwrap();
            assert!(
                e.starts_with(&format!("phase 2: #{t} is a board gate")),
                "{e}"
            );
            // A line kept on its board row: the row holds the gate.
            assert_eq!(refusal("2", &line, None, true), None, "{t}");
        }
        assert_eq!(
            refusal("2", "P2 b #at/tomorrow", None, true).unwrap(),
            "phase 2: #at/tomorrow names no time the queue reads; write #at/YYYY-MM-DD/HHMM or (at YYYY-MM-DD HH:MM)"
        );
        // at/2599 was carried as at:25:99, and a day its month does not have as that day.
        for t in ["at/2599", "at/2026-02-31/0900"] {
            let line = format!("P2 b #{t}");
            assert_eq!(line_tags(&line).at, None, "{t}");
            let e = refusal("2", &line, None, false).unwrap();
            assert!(e.contains("names no time the queue reads"), "{e}");
        }
        assert!(prose_at("P2 b: not before 2026-02-31 09:00").is_err());
        let two = Some("phase 2: its line names two start times; hold the phase to one");
        assert_eq!(
            refusal("2", "P2 b #at/0900 #at/1000", None, false).as_deref(),
            two
        );
        let marker = Some("at/2026-12-23/0300");
        assert_eq!(
            refusal("2", "P2 b #at/2026-12-24/0300", marker, false).as_deref(),
            two
        );
        assert_eq!(
            refusal("2", "P2 b #at/2026-12-23/0300 #needs/x", marker, false),
            None
        );
    }
}
