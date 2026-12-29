//! A board row's `#<namespace>/<value>` tags, as `.local/lib/row-tags.sh` reads them for the bash
//! tools (fleet-triage, project-stage-check and the bash walks): the Rust tools' one reader, which
//! the shepherd's budgets and fleet-dispatch's board walk share.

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

/// `row_owner_set`: human or agent from the row's `#owner/` tag in any case, else `lane`, the
/// sheet the row sits on (notes-cli's agent_sheet::owner_of reads it the same way).
pub fn owner(text: &str, lane: &str) -> String {
    match tag_of(&text.to_lowercase(), "owner") {
        o @ ("human" | "agent") => o.to_string(),
        _ => lane.to_string(),
    }
}

/// Whether a queue item's `tags` make its PR the human's to approve whatever its `pr_owner`: a
/// `legal-pr` or `auth-pr` item, as fleet-dispatch's human_approves_pr (adopt.sh) reads it.
pub fn human_approves(tags: &str) -> bool {
    tags.split_whitespace()
        .any(|t| t == "legal-pr" || t == "auth-pr")
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn size_and_owner_read_their_tag_in_any_case() {
        assert_eq!(size("- [ ] a #SIZE/xl"), "");
        assert_eq!(size("- [ ] a #size/XL"), "XL");
        assert_eq!(size("- [ ] a #size/huge"), "");
        assert_eq!(owner("- [ ] a #Owner/Human", "agent"), "human");
        assert_eq!(owner("- [ ] a #owner/bob", "agent"), "agent");
        assert_eq!(owner("- [ ] a <!-- #owner/human -->", "agent"), "agent");
    }
}
