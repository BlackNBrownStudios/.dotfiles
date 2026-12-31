//! A board row's `#<namespace>/<value>` tags, as `.local/lib/row-tags.sh` reads them for the bash
//! tools (fleet-triage, project-stage-check and the bash walks): the Rust tools' one reader, which
//! the shepherd's budgets and fleet-dispatch's board walk share; and the `reopened:` stamp on its
//! marker, which fleet-bench and the queue's already-finished check share. A row's owner is not read
//! here: agent_core::rows::owner, the one parser notes-cli and fleet share.

use fleet_base::clock;
use fleet_base::json::Value;

/// The text before its first `<!--`: a tag inside a proof stamp is record, not routing.
pub fn said(text: &str) -> &str {
    text.find("<!--").map_or(text, |i| &text[..i])
}

/// The value of the row's first `#<ns>/<value>` tag, or "": `tag_of`'s
/// `[[:space:]]#ns/([A-Za-z0-9_.-]*[A-Za-z0-9_-])` on " " + the said text, so a tag follows
/// whitespace or starts the text, and its value never ends in a dot (`#size/s.` reads `s`).
pub fn tag_of<'a>(text: &'a str, ns: &str) -> &'a str {
    let body = said(text);
    let lead = format!("#{ns}/");
    let ok = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-');
    let mut prev_space = true; // tag_of reads " " + the text
    for (i, c) in body.char_indices() {
        if prev_space && body[i..].starts_with(&lead) {
            let rest = &body[i + lead.len()..];
            let run = &rest[..rest.find(|c: char| !ok(c)).unwrap_or(rest.len())];
            let tag = run.trim_end_matches('.');
            if !tag.is_empty() {
                return tag;
            }
        }
        prev_space = matches!(c, ' ' | '\t' | '\n' | '\x0b' | '\x0c' | '\r');
    }
    ""
}

/// `row_size_set`: S, M, L or XL from the row's `#size/` tag in any case, "" for none or another word.
pub fn size(text: &str) -> &'static str {
    size_word(tag_of(text, "size"))
}

/// S, M, L or XL from a size word in any case (a `#size/` tag's value, a board row's `size`), "" for
/// another word.
pub fn size_word(word: &str) -> &'static str {
    match word.to_ascii_lowercase().as_str() {
        "s" => "S",
        "m" => "M",
        "l" => "L",
        "xl" => "XL",
        _ => "",
    }
}

/// Whether a queue item's `tags` make its PR the human's to approve whatever its `pr_owner`: a
/// `legal-pr` or `auth-pr` item, as fleet-dispatch's human_approves_pr (adopt.sh) reads it.
pub fn human_approves(tags: &str) -> bool {
    tags.split_whitespace()
        .any(|t| t == "legal-pr" || t == "auth-pr")
}

/// When a board row (a `notes board --json` row) was last reopened: the epoch of the first
/// `reopened:<UTC second>` token on its marker that has a value, 0 for none or one that is not
/// `%Y-%m-%dT%H:%M:%SZ` (jq's `fromdateiso8601`, so a fraction reads 0). `notes ptask reopen` stamps
/// it in the shared store, so a host that did not reopen the row reads it too, where the
/// `reopened` log event is only on the host that wrote it (ar-6521, ar-13032).
pub fn reopened_at(row: &Value) -> i64 {
    let mut rest = row.at("marker").as_str().unwrap_or("");
    while let Some(i) = rest.find("reopened:") {
        let tail = &rest[i + "reopened:".len()..];
        let tok = tail.split(' ').next().unwrap_or("");
        if !tok.is_empty() {
            return if tok.contains('.') {
                0
            } else {
                clock::iso_epoch(tok).unwrap_or(0)
            };
        }
        rest = tail;
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json;

    #[test]
    fn reopened_at_reads_the_first_marker_token() {
        let t = 1_764_547_200; // 2025-12-01T00:00:00Z
        let row = |m: &str| json::parse(&format!(r#"{{"marker":"{m}"}}"#)).unwrap();
        assert_eq!(
            reopened_at(&row(&format!("run:1 reopened:{}", clock::utc_z(t)))),
            t
        );
        assert_eq!(reopened_at(&row("reopened: x reopened:nope")), 0);
        assert_eq!(
            reopened_at(&row("reopened:2025-12-01T00:00:00.5Z")),
            0,
            "a fraction"
        );
        assert_eq!(reopened_at(&json::parse("{}").unwrap()), 0);
    }

    #[test]
    fn a_legal_or_auth_pr_item_is_the_humans_to_approve() {
        for (tags, want) in [
            ("agent auth-pr", true),
            ("legal-pr", true),
            ("red legal-prose", false),
            ("", false),
        ] {
            assert_eq!(human_approves(tags), want, "{tags}");
        }
    }

    #[test]
    fn tag_of_reads_the_first_tag_before_any_comment() {
        assert_eq!(tag_of("fix it #size/m #size/l", "size"), "m");
        assert_eq!(tag_of("#size/S. trailing dot", "size"), "S");
        assert_eq!(tag_of("fix it <!-- #size/l -->", "size"), "");
        assert_eq!(tag_of("fix#size/m glued", "size"), "");
        assert_eq!(tag_of("x #size/... #size/xl", "size"), "xl");
        assert_eq!(tag_of("x\t#tier/2", "tier"), "2");
        assert_eq!(tag_of("x #Tier/2", "tier"), "");
    }

    #[test]
    fn size_reads_its_tag_value_in_any_case() {
        assert_eq!(size("- [ ] a #SIZE/xl"), "");
        assert_eq!(size("- [ ] a #size/XL"), "XL");
        assert_eq!(size("- [ ] a #size/huge"), "");
    }
}
